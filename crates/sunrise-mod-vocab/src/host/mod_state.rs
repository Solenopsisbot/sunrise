//! Host method declarations; access defaults and game forwarders are generated.
#![allow(unused_variables)]
use crate::*;
/// The host's methods both sides share of the `mod_state` area, implemented by the game and reached through [`Host`].
#[sunrise_mod_api_macros::host_area]
pub trait ModStateHost {
    /// Side: both.
    /// Engine capture adapter. Use `AttachmentQueries::capture` or `AttachmentQueries::query`.
    // hidden: the game implements it; mods reach it only through `AttachmentQueries`.
    #[doc(hidden)]
    fn attachment_query(
        &self,
        key: &AttachmentCaptureKey<'_>,
    ) -> Result<AttachmentBatch, AttachmentError>;
    /// Side: both.
    /// Borrow this host for an attachment snapshot read in its transaction. Pass the
    /// result to `row.with_value` or `query.get`; it does not open a transaction.
    fn attachment_read_scope(&self) -> Result<AttachmentReadScope<'_>, AttachmentRowError>;
    /// Side: both.
    /// The server-owned holders' attachments; `key.get(host, holder, read)` reads
    /// one through an issued [`AttachmentKey`]. On a client it is the copy of
    /// what the server synced: `set` and `remove` change only the copy.
    fn attachments(&mut self) -> &mut dyn AttachmentStore;
    /// Side: both.
    /// Read-only attachment view for [`AttachmentKey::read`]: uses the same maps and decoded-value cache without inserting defaults or allocating holder maps.
    fn attachments_read(&self) -> &dyn AttachmentStoreRead;
}

/// The handles' writes of the `mod_state` area, implemented by the game and reached through [`BackendMut`].
// hidden: a handle's backend, reached through [`BackendMut`]; mods call the handle, never this trait
#[doc(hidden)]
#[sunrise_mod_api_macros::host_area]
pub trait ModStateBackendMut {
    /// Side: server.
    /// The server's answer for [`LevelRef`]'s attachment methods: run `visit` with the map
    /// `level` keeps for itself (the one `Holder::Level` names while that level is in place),
    /// whichever level is in place now, or refuse with
    /// [`AttachmentError::MissingHolder`] for a level the server has not opened (a handle of an
    /// earlier open, or a dimension it never opened). Reads and writes reach a parked level
    /// without moving it into place.
    #[manual_handle]
    fn level_attachments(
        &mut self,
        level: LevelRef,
        visit: &mut dyn FnMut(&mut dyn AttachmentStore),
    ) -> Result<(), AttachmentError> {
        Err(AttachmentError::MissingHolder)
    }
}

/// The handles' client writes of the `mod_state` area, implemented by the game and reached through [`ClientBackendMut`].
// hidden: a handle's backend, reached through [`ClientBackendMut`]; mods call the handle, never this trait
#[doc(hidden)]
#[sunrise_mod_api_macros::host_area]
pub trait ModStateClientBackendMut {
    /// Side: client.
    /// The client's answer for [`LevelRef`]'s attachment methods: run `visit` with the map the
    /// level `level` keeps for itself, which is the level this client shows, or refuse with
    /// [`AttachmentError::MissingHolder`] before login, for a level it does not show and for one
    /// it only views.
    #[manual_handle]
    fn level_attachments(
        &mut self,
        level: LevelRef,
        visit: &mut dyn FnMut(&mut dyn AttachmentStore),
    ) -> Result<(), AttachmentError> {
        Err(AttachmentError::MissingHolder)
    }
}

/// The server host's methods of the `mod_state` area, implemented by the game and reached through [`ServerHost`].
#[sunrise_mod_api_macros::host_area]
pub trait ModStateServerHost {
    /// Side: server.
    /// Validate the capture's transaction, if any, and residency in the current dimension
    /// immediately before an ordinary journaled attachment write. The token comes from a
    /// captured row, not from disk or the network. Returns `Unavailable` outside the
    /// world phase. In the world phase, `OutsideTransaction` for an expired frame takes
    /// precedence over `StaleHolder` for missing or mismatched residency. This does not
    /// open a transaction.
    fn attachment_validate_write(
        &self,
        token: AttachmentWriteToken,
    ) -> Result<(), AttachmentRowError>;
    /// Side: server.
    /// Where the transaction system is (`Transaction.getLifecycle`): none open, one open, a
    /// nested one closing, or the outermost closing while the game tells the world of a commit.
    fn transaction_lifecycle(&self) -> TransactionLifecycle;
    /// Side: server.
    /// Runs `task` once after `delay_ticks` server ticks, matching vanilla's
    /// `MinecraftServer.schedule(TickTask)` / `BlockableEventLoop.runAllTasks`. Due tasks drain to
    /// exhaustion after both the `server_tick` start hook and the `server_tick` end hook, so
    /// `delay_ticks == 0` runs in the current tick (including `0`-delay tasks scheduled from inside
    /// a running task). A paused server does not advance the delay. Tasks due together run in the
    /// order they were scheduled.
    ///
    /// Move owned data into the closure, not the current host or event. The task gets a fresh
    /// server host on the same thread. When scheduled inside a mod call, it runs (and drops on
    /// cancel or shutdown) under that mod's identity. A panic rolls back its journaled writes,
    /// disables that mod's delayed callbacks for the session, and names the mod in the log and
    /// in a system toast offered to `toast_add` in the integrated server owner's window.
    /// The tick and other mods' tasks carry on. If a capture's destructor panics on cancellation
    /// or world close, the same scheduling owner loses its delayed callbacks for the session and
    /// is named in the log and in a system toast that bypasses `toast_add`. Cancellation and
    /// world cleanup continue. A phase refusal rolls back the task and is logged each time
    /// without disabling it.
    ///
    /// Tasks whose mod is disabled, or whose delayed callbacks have been disabled, are discarded
    /// when due. Reaching [`MAX_PENDING_TASKS`] logs a warning naming the mod and returns
    /// [`ScheduleError::TooMany`]. Calls outside a mod call also succeed without a shared global
    /// cap. Pending tasks are dropped with the world and are not saved.
    fn schedule_task(
        &mut self,
        delay_ticks: u32,
        task: Box<dyn FnOnce(&mut dyn ServerHost)>,
    ) -> Result<TaskId, ScheduleError>;
    /// Side: server.
    /// Withdraws the waiting task identified by the opaque capability `id`: returns `true` if it
    /// was still waiting. A panic while dropping an attributed task's captures is reported against
    /// the scheduling mod, disables that mod's delayed callbacks and does not unwind through the
    /// caller.
    fn cancel_task(&mut self, id: TaskId) -> bool;
}
