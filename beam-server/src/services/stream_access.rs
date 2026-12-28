//! Whether a response already being sent may still be (issue #692).
//!
//! A film is one response that lasts hours, and the checks its request passed
//! are as old as it is. So while it runs they are made again, every
//! [`RECHECK_INTERVAL`]: is the session it was opened with still live, is its
//! user still allowed in, and may they still see the title.
//!
//! Asked on a schedule rather than told, because access ends in ways nothing
//! announces: a session lapses, a title is re-rated, a row is changed by hand.
//! A response shorter than the interval costs nothing more, and a long one a
//! few indexed reads every few seconds (NFR-308).

use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use beam_auth::utils::repository::UserRepository;
use beam_auth::utils::session_store::SessionStore;
use beam_domain::services::Clock;
use uuid::Uuid;

use crate::services::access::AccessService;

/// The longest a stream runs on after its access ends.
pub const RECHECK_INTERVAL: Duration = Duration::from_secs(5);

/// How long a stream runs on when the check itself fails. A database that
/// restarts must not cut every film being watched; one that stays away must
/// not leave a revoked one running.
pub const UNCONFIRMED_LIMIT: Duration = Duration::from_secs(60);

/// Why a running stream was ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum AccessEnded {
    #[error("its session ended")]
    SessionEnded,
    #[error("its user was disabled or removed")]
    AccountDisabled,
    #[error("its user may no longer see the title")]
    TitleHidden,
    #[error("its access could not be checked for too long")]
    Unconfirmed,
}

#[derive(Debug, Clone, Copy)]
struct Checked {
    /// When access was last asked about.
    asked: Instant,
    /// When it was last found to hold.
    confirmed: Instant,
}

/// What [`StreamAccess`] asks.
#[derive(Debug, Clone)]
pub struct StreamAccessDependencies {
    pub sessions: Arc<dyn SessionStore>,
    pub users: Arc<dyn UserRepository>,
    pub access: Arc<AccessService>,
    pub clock: Arc<dyn Clock>,
}

/// One response's standing: see the module documentation.
#[derive(Debug)]
pub struct StreamAccess {
    dependencies: StreamAccessDependencies,
    session_id: Uuid,
    user_id: Uuid,
    file_id: Uuid,
    checked: Mutex<Checked>,
}

impl StreamAccess {
    /// Standing as of now, for a request that has just been let in.
    pub fn granted(
        dependencies: StreamAccessDependencies,
        session_id: Uuid,
        user_id: Uuid,
        file_id: Uuid,
    ) -> Self {
        let now = dependencies.clock.monotonic();
        Self {
            dependencies,
            session_id,
            user_id,
            file_id,
            checked: Mutex::new(Checked {
                asked: now,
                confirmed: now,
            }),
        }
    }

    /// Whether more may be sent. Asks the stores at most once per
    /// [`RECHECK_INTERVAL`].
    ///
    /// # Errors
    ///
    /// [`AccessEnded`], naming the first reason found.
    pub async fn confirm(&self) -> Result<(), AccessEnded> {
        let now = self.dependencies.clock.monotonic();
        let confirmed = {
            let mut checked = self.checked.lock().unwrap_or_else(PoisonError::into_inner);
            if now.saturating_duration_since(checked.asked) < RECHECK_INTERVAL {
                return Ok(());
            }
            checked.asked = now;
            checked.confirmed
        };
        match self.ended().await {
            Ok(None) => {
                self.checked
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .confirmed = now;
                Ok(())
            }
            Ok(Some(reason)) => Err(reason),
            Err(error) => {
                tracing::warn!(error, "could not check whether a running stream may go on");
                if now.saturating_duration_since(confirmed) < UNCONFIRMED_LIMIT {
                    Ok(())
                } else {
                    Err(AccessEnded::Unconfirmed)
                }
            }
        }
    }

    async fn ended(&self) -> Result<Option<AccessEnded>, String> {
        let StreamAccessDependencies {
            sessions,
            users,
            access,
            clock: _,
        } = &self.dependencies;
        let session = sessions.get_by_id(self.session_id).await;
        if session.map_err(|e| e.to_string())?.is_none() {
            return Ok(Some(AccessEnded::SessionEnded));
        }
        let user = users.find_by_id(self.user_id).await;
        if user
            .map_err(|e| e.to_string())?
            .is_none_or(|user| user.disabled)
        {
            return Ok(Some(AccessEnded::AccountDisabled));
        }
        let policy = access
            .policy(self.user_id)
            .await
            .map_err(|e| e.to_string())?;
        let hidden = access.hides_file(&policy, self.file_id).await;
        Ok(hidden
            .map_err(|e| e.to_string())?
            .then_some(AccessEnded::TitleHidden))
    }
}
