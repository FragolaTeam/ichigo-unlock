//! Wuthering Waves: patches `LocalStorage.db` (SQLite) and `GameUserSettings.ini`.
//! Must run while the game is NOT running (the game rewrites both on exit).
//! Fully portable: also works natively on Linux against a game directory.

use std::path::Path;
use std::time::Duration;

use rusqlite::{params, Connection, OpenFlags};

use super::wuwa_data::{menu_data_json, play_menu_info_json};
use crate::cli::RunArgs;
use crate::engine::{fsutil, ini_edit};
use crate::error::{Error, Result};
use crate::{log_info, log_warn};

const DB_REL: &str = "Client/Saved/LocalStorage/LocalStorage.db";
const INI_REL: &str = "Client/Saved/Config/WindowsNoEditor/GameUserSettings.ini";
const INI_SECTION: &str = "/Script/Engine.GameUserSettings";
/// Executables of the game; used (on Windows) to warn when it is running.
#[cfg(windows)]
pub(super) const GAME_PROCESSES: [&str; 2] = ["Client-Win64-Shipping.exe", "Wuthering Waves.exe"];
const TRIGGER_NAME: &str = "prevent_custom_frame_rate_update";

pub fn run(args: &RunArgs) -> Result<()> {
    let Some(game_path) = args.game_path.as_deref().filter(|p| !p.as_os_str().is_empty()) else {
        return Err(Error::Usage("wuwa_global requires <game_path> (the game install directory)".into()));
    };
    let db = game_path.join(DB_REL);
    let ini = game_path.join(INI_REL);
    fsutil::require_file(&db).map_err(hint_first_launch)?;
    fsutil::require_file(&ini).map_err(hint_first_launch)?;

    let fps = args.game.effective_fps(args.target_fps);
    for f in [&db, &ini] {
        match fsutil::backup_once(f) {
            Ok(Some(b)) => log_info!("backup created: {}", b.display()),
            Ok(None) => {}
            Err(e) => log_warn!("backup skipped: {e}"),
        }
    }

    // Everything that can fail while merely *reading* happens before the first
    // write, so an unreadable INI never leaves a patched database behind.
    let ini_updated = plan_ini(&ini, fps)?;
    patch_database(&db, fps)?;
    fsutil::atomic_write(&ini, ini_updated.as_bytes())?;
    log_info!("Wuthering Waves FPS unlocked to {fps}");
    Ok(())
}

fn hint_first_launch(e: Error) -> Error {
    match e {
        Error::NotFound(m) => Error::NotFound(format!("{m}. Launch the game once so it creates its settings files.")),
        other => other,
    }
}

/// Removes the FPS-lock trigger left by `run`. The stored values stay as they
/// are and no backup is restored (a first-run backup can predate a game update).
pub fn revert(game_path: &Path) -> Result<()> {
    if game_path.as_os_str().is_empty() {
        return Err(Error::Usage("revert needs <game_path> (the game install directory)".into()));
    }
    let db = game_path.join(DB_REL);
    fsutil::require_file(&db).map_err(hint_first_launch)?;
    if remove_trigger(&db)? {
        log_info!("Wuthering Waves FPS lock removed; the game can change its frame rate again");
    } else {
        log_info!("no Ichigo trigger found; nothing to revert");
    }
    Ok(())
}

/// Returns whether the trigger existed.
pub fn remove_trigger(path: &Path) -> Result<bool> {
    let mut conn =
        Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_NO_MUTEX)?;
    conn.busy_timeout(Duration::from_secs(10))?;
    let tx = conn.transaction()?;
    let existed: bool = tx.query_row(
        "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type = 'trigger' AND name = ?1)",
        params![TRIGGER_NAME],
        |r| r.get(0),
    )?;
    if existed {
        tx.execute_batch(&format!("DROP TRIGGER {TRIGGER_NAME};"))?;
    }
    tx.commit()?;
    Ok(existed)
}

pub fn trigger_sql(fps: u32) -> String {
    format!(
        "CREATE TRIGGER {TRIGGER_NAME} AFTER UPDATE OF value ON LocalStorage \
         WHEN NEW.key = 'CustomFrameRate' \
         BEGIN UPDATE LocalStorage SET value = {fps} WHERE key = 'CustomFrameRate'; END;"
    )
}

/// All-or-nothing: everything happens in one transaction.
pub fn patch_database(path: &Path, fps: u32) -> Result<()> {
    // READ_WRITE without CREATE: a wrong path must fail, not create an empty DB.
    let mut conn =
        Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_NO_MUTEX)?;
    conn.busy_timeout(Duration::from_secs(10))?;
    let tx = conn.transaction()?;

    let has_table: bool = tx.query_row(
        "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = 'LocalStorage')",
        [],
        |r| r.get(0),
    )?;
    if !has_table {
        return Err(Error::InvalidData("LocalStorage table not found; is this the right database?".into()));
    }

    tx.execute_batch(&format!("DROP TRIGGER IF EXISTS {TRIGGER_NAME};"))?;

    let updated =
        tx.execute("UPDATE LocalStorage SET value = ?1 WHERE key = 'CustomFrameRate'", params![fps.to_string()])?;
    if updated == 0 {
        if let Err(e) =
            tx.execute("INSERT INTO LocalStorage (key, value) VALUES ('CustomFrameRate', ?1)", params![fps.to_string()])
        {
            log_warn!("CustomFrameRate row missing and could not be inserted: {e}");
        }
    }

    tx.execute("DELETE FROM LocalStorage WHERE key IN ('MenuData', 'PlayMenuInfo')", [])?;
    tx.execute("INSERT INTO LocalStorage (key, value) VALUES (?1, ?2)", params!["MenuData", menu_data_json()])?;
    tx.execute(
        "INSERT INTO LocalStorage (key, value) VALUES (?1, ?2)",
        params!["PlayMenuInfo", play_menu_info_json()],
    )?;

    // Re-asserts the value whenever the game tries to change it.
    tx.execute_batch(&trigger_sql(fps))?;
    tx.commit()?;
    Ok(())
}

/// Reads the INI and computes its new content without writing anything.
pub fn plan_ini(path: &Path, fps: u32) -> Result<String> {
    let original = std::fs::read_to_string(path).map_err(|e| Error::io(format!("reading {}", path.display()), e))?;
    Ok(ini_edit::set_key(&original, INI_SECTION, "FramePace", &fps.to_string()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::path::PathBuf;

    fn patch_ini(path: &Path, fps: u32) -> Result<()> {
        let updated = plan_ini(path, fps)?;
        fsutil::atomic_write(path, updated.as_bytes())
    }

    fn temp(name: &str) -> PathBuf {
        std::env::temp_dir().join(format!("ichigo_wuwa_{}_{}", std::process::id(), name))
    }

    fn make_db(path: &Path) {
        let c = Connection::open(path).unwrap();
        c.execute_batch(
            "CREATE TABLE LocalStorage (key TEXT PRIMARY KEY, value TEXT);
             INSERT INTO LocalStorage VALUES ('CustomFrameRate', '60');
             INSERT INTO LocalStorage VALUES ('MenuData', 'old');
             INSERT INTO LocalStorage VALUES ('Unrelated', 'keep');",
        )
        .unwrap();
    }

    fn get(c: &Connection, k: &str) -> Option<String> {
        c.query_row("SELECT value FROM LocalStorage WHERE key = ?1", params![k], |r| r.get(0)).ok()
    }

    #[test]
    fn database_patch_sets_rows_and_trigger() {
        let p = temp("a.db");
        let _ = fs::remove_file(&p);
        make_db(&p);
        patch_database(&p, 120).unwrap();

        let c = Connection::open(&p).unwrap();
        assert_eq!(get(&c, "CustomFrameRate").as_deref(), Some("120"));
        assert_eq!(get(&c, "Unrelated").as_deref(), Some("keep"));
        assert!(get(&c, "MenuData").unwrap().contains("___Map___"));
        assert!(get(&c, "PlayMenuInfo").unwrap().starts_with('{'));

        // The trigger must undo a later change by the game.
        c.execute("UPDATE LocalStorage SET value = '30' WHERE key = 'CustomFrameRate'", []).unwrap();
        assert_eq!(get(&c, "CustomFrameRate").as_deref(), Some("120"));
        drop(c);

        // Idempotent.
        patch_database(&p, 90).unwrap();
        let c = Connection::open(&p).unwrap();
        assert_eq!(get(&c, "CustomFrameRate").as_deref(), Some("90"));
        drop(c);
        let _ = fs::remove_file(&p);
    }

    #[test]
    fn revert_removes_the_trigger_and_keeps_values() {
        let p = temp("revert.db");
        let _ = fs::remove_file(&p);
        make_db(&p);
        patch_database(&p, 120).unwrap();

        assert!(remove_trigger(&p).unwrap());
        assert!(!remove_trigger(&p).unwrap(), "second call: nothing left to remove");

        let c = Connection::open(&p).unwrap();
        c.execute("UPDATE LocalStorage SET value = '30' WHERE key = 'CustomFrameRate'", []).unwrap();
        assert_eq!(get(&c, "CustomFrameRate").as_deref(), Some("30"), "the game can change it again");
        drop(c);
        let _ = fs::remove_file(&p);
    }

    #[test]
    fn revert_requires_an_existing_database() {
        assert!(matches!(revert(Path::new("")), Err(Error::Usage(_))));
        assert!(revert(&temp("no_such_game")).is_err());
    }

    #[test]
    fn missing_database_is_an_error_and_not_created() {
        let p = temp("missing.db");
        let _ = fs::remove_file(&p);
        assert!(patch_database(&p, 60).is_err());
        assert!(!p.exists());
    }

    #[test]
    fn wrong_database_is_rejected() {
        let p = temp("wrong.db");
        let _ = fs::remove_file(&p);
        Connection::open(&p).unwrap().execute_batch("CREATE TABLE other (a);").unwrap();
        assert!(matches!(patch_database(&p, 60), Err(Error::InvalidData(_))));
        let _ = fs::remove_file(&p);
    }

    #[test]
    fn ini_patch_writes_frame_pace() {
        let p = temp("g.ini");
        fs::write(&p, "[/Script/Engine.GameUserSettings]\r\nFramePace=30\r\n").unwrap();
        patch_ini(&p, 120).unwrap();
        assert_eq!(fs::read_to_string(&p).unwrap(), "[/Script/Engine.GameUserSettings]\r\nFramePace=120\r\n");
        let _ = fs::remove_file(&p);
    }

    #[test]
    fn unreadable_ini_is_detected_before_the_database_is_touched() {
        let root = temp("game");
        let _ = fs::remove_dir_all(&root);
        let db = root.join(DB_REL);
        let ini = root.join(INI_REL);
        fs::create_dir_all(db.parent().unwrap()).unwrap();
        fs::create_dir_all(ini.parent().unwrap()).unwrap();
        make_db(&db);
        fs::write(&ini, [0xFFu8, 0xFE, 0x00, 0xD8]).unwrap(); // not valid UTF-8

        let args = RunArgs {
            game: crate::game_id::GameId::WutheringWavesGlobal,
            target_fps: 120,
            refresh_delay_ms: 0,
            init_delay_ms: 0,
            game_path: Some(root.clone()),
        };
        assert!(run(&args).is_err());

        let c = Connection::open(&db).unwrap();
        assert_eq!(get(&c, "CustomFrameRate").as_deref(), Some("60"), "database must stay untouched");
        drop(c);
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn plan_ini_does_not_write() {
        let p = temp("plan.ini");
        fs::write(&p, "[/Script/Engine.GameUserSettings]\nFramePace=30\n").unwrap();
        let planned = plan_ini(&p, 90).unwrap();
        assert!(planned.contains("FramePace=90"));
        assert!(fs::read_to_string(&p).unwrap().contains("FramePace=30"));
        let _ = fs::remove_file(&p);
    }

    #[test]
    fn run_requires_game_path() {
        let args = RunArgs {
            game: crate::game_id::GameId::WutheringWavesGlobal,
            target_fps: 60,
            refresh_delay_ms: 0,
            init_delay_ms: 0,
            game_path: None,
        };
        assert!(matches!(run(&args), Err(Error::Usage(_))));
    }
}
