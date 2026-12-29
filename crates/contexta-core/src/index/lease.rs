use std::time::{SystemTime, UNIX_EPOCH};

use rusqlite::{params, OptionalExtension};

use crate::error::Result;
use crate::index::db::IndexDb;

pub const LEASE_TIMEOUT_SECS: i64 = 30;

fn now_unix_secs() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

pub struct LeaseGuard<'a> {
    db: &'a IndexDb,
    name: String,
    pid: u32,
    released: bool,
}

impl<'a> LeaseGuard<'a> {
    pub fn name(&self) -> &str {
        &self.name
    }

    pub fn heartbeat(&self) -> Result<()> {
        let now = now_unix_secs();
        self.db.conn.execute(
            "UPDATE lease SET heartbeat = ?1 WHERE name = ?2 AND owner_pid = ?3",
            params![now, self.name, self.pid as i64],
        )?;
        Ok(())
    }

    pub fn release(mut self) -> Result<()> {
        self.release_inner();
        Ok(())
    }

    fn release_inner(&mut self) {
        if self.released {
            return;
        }
        self.released = true;
        let _ = self.db.conn.execute(
            "DELETE FROM lease WHERE name = ?1 AND owner_pid = ?2",
            params![self.name, self.pid as i64],
        );
    }
}

impl Drop for LeaseGuard<'_> {
    fn drop(&mut self) {
        self.release_inner();
    }
}

/// Owned lease token usable across separate lock acquisitions on `IndexHandle`.
#[derive(Debug, Clone)]
pub struct LeaseToken {
    pub name: String,
    pub pid: u32,
}

impl LeaseToken {
    pub fn heartbeat(&self, db: &IndexDb) -> Result<()> {
        heartbeat_lease(db, &self.name, self.pid)
    }

    pub fn release(&self, db: &IndexDb) {
        release_lease(db, &self.name, self.pid);
    }
}

pub fn try_acquire_lease<'a>(
    db: &'a IndexDb,
    name: &str,
    kind: &str,
) -> Result<Option<LeaseGuard<'a>>> {
    let pid = std::process::id();
    if try_acquire_lease_for_pid(db, name, kind, pid)? {
        Ok(Some(LeaseGuard {
            db,
            name: name.to_string(),
            pid,
            released: false,
        }))
    } else {
        Ok(None)
    }
}

pub fn try_acquire_lease_token(db: &IndexDb, name: &str, kind: &str) -> Result<Option<LeaseToken>> {
    let pid = std::process::id();
    if try_acquire_lease_for_pid(db, name, kind, pid)? {
        Ok(Some(LeaseToken {
            name: name.to_string(),
            pid,
        }))
    } else {
        Ok(None)
    }
}

pub fn try_acquire_lease_for_pid(db: &IndexDb, name: &str, kind: &str, pid: u32) -> Result<bool> {
    let now = now_unix_secs();
    db.execute_immediate(|conn| {
        let existing: Option<(i64, String, i64)> = conn
            .query_row(
                "SELECT owner_pid, owner_kind, heartbeat FROM lease WHERE name = ?1",
                params![name],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
            .optional()?;

        if let Some((owner_pid, _owner_kind, heartbeat)) = existing {
            let stale = now - heartbeat > LEASE_TIMEOUT_SECS;
            let alive = owner_pid > 0 && is_pid_alive(owner_pid as u32);
            if !stale && alive && owner_pid as u32 != pid {
                return Ok(false);
            }
        }

        conn.execute(
            "INSERT INTO lease(name, owner_pid, owner_kind, heartbeat)
             VALUES(?1, ?2, ?3, ?4)
             ON CONFLICT(name) DO UPDATE SET
               owner_pid = excluded.owner_pid,
               owner_kind = excluded.owner_kind,
               heartbeat = excluded.heartbeat",
            params![name, pid as i64, kind, now],
        )?;
        Ok(true)
    })
}

pub fn heartbeat_lease(db: &IndexDb, name: &str, pid: u32) -> Result<()> {
    let now = now_unix_secs();
    db.conn.execute(
        "UPDATE lease SET heartbeat = ?1 WHERE name = ?2 AND owner_pid = ?3",
        params![now, name, pid as i64],
    )?;
    Ok(())
}

pub fn release_lease(db: &IndexDb, name: &str, pid: u32) {
    let _ = db.conn.execute(
        "DELETE FROM lease WHERE name = ?1 AND owner_pid = ?2",
        params![name, pid as i64],
    );
}

pub fn current_lease_owner(db: &IndexDb, name: &str) -> Result<Option<(u32, String, i64)>> {
    let row = db
        .conn
        .query_row(
            "SELECT owner_pid, owner_kind, heartbeat FROM lease WHERE name = ?1",
            params![name],
            |r| Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?, r.get::<_, i64>(2)?)),
        )
        .optional()?;
    Ok(row.map(|(p, k, h)| (p.max(0) as u32, k, h)))
}

#[cfg(windows)]
pub fn is_pid_alive(pid: u32) -> bool {
    if pid == 0 {
        return false;
    }
    const PROCESS_QUERY_LIMITED_INFORMATION: u32 = 0x1000;
    const STILL_ACTIVE: u32 = 259;
    const ERROR_ACCESS_DENIED: u32 = 5;
    unsafe extern "system" {
        fn OpenProcess(access: u32, inherit: i32, pid: u32) -> *mut core::ffi::c_void;
        fn GetExitCodeProcess(process: *mut core::ffi::c_void, exit_code: *mut u32) -> i32;
        fn CloseHandle(handle: *mut core::ffi::c_void) -> i32;
        fn GetLastError() -> u32;
    }
    unsafe {
        let h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if h.is_null() {
            return GetLastError() == ERROR_ACCESS_DENIED;
        }
        let mut code: u32 = 0;
        let ok = GetExitCodeProcess(h, &mut code);
        CloseHandle(h);
        ok != 0 && code == STILL_ACTIVE
    }
}

#[cfg(unix)]
pub fn is_pid_alive(pid: u32) -> bool {
    if pid == 0 {
        return false;
    }
    unsafe extern "C" {
        fn kill(pid: i32, sig: i32) -> i32;
    }
    // sig=0 checks whether process exists without sending a signal.
    let rc = unsafe { kill(pid as i32, 0) };
    if rc == 0 {
        return true;
    }
    std::io::Error::last_os_error().raw_os_error() == Some(1) // EPERM
}

#[cfg(not(any(windows, unix)))]
pub fn is_pid_alive(_pid: u32) -> bool {
    false
}
