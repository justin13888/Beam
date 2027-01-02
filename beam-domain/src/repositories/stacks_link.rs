use async_trait::async_trait;
use chrono::{DateTime, Utc};
use sea_orm::DbErr;
use uuid::Uuid;

use crate::models::stacks_link::{
    NewStacksPairing, RedeemedPairing, StacksAccountLink, StacksPairing,
};

/// The links between users' accounts and accounts on the connected Stacks
/// server, the pairings that make them, and the ended links Stacks has yet to
/// hear of (issue #725).
///
/// Reading a pairing says nothing of its age: the caller compares
/// `expires_at`.
#[async_trait]
pub trait StacksLinkRepository: Send + Sync + std::fmt::Debug {
    /// Begins a pairing in place of the one the user had. A link that one was
    /// redeemed for is ended at `now`, as [`Self::end_for_user`] ends it.
    async fn begin_pairing(
        &self,
        pairing: NewStacksPairing,
        now: DateTime<Utc>,
    ) -> Result<(), DbErr>;

    async fn pairing_by_code(&self, code_hash: &str) -> Result<Option<StacksPairing>, DbErr>;

    async fn pairing_of_user(&self, user_id: Uuid) -> Result<Option<StacksPairing>, DbErr>;

    /// The pairing redeemed for `link`.
    async fn pairing_by_link(&self, link: Uuid) -> Result<Option<StacksPairing>, DbErr>;

    /// Spends a code that has not expired at `now`, and gives the pairing
    /// until `expires_at` to be confirmed. Atomic: of two links at once, one
    /// gets it.
    ///
    /// Repeating it for the same link answers the same and changes nothing.
    /// `None` for any other code, and for a link id that is in use.
    async fn redeem(
        &self,
        code_hash: &str,
        redeemed: RedeemedPairing,
        now: DateTime<Utc>,
        expires_at: DateTime<Utc>,
    ) -> Result<Option<StacksPairing>, DbErr>;

    /// Makes the pairing redeemed for `link` a link, whatever its age, and
    /// answers whether there was one. It replaces any link of the same user or
    /// of the same Stacks account, which is ended and waits for Stacks to be
    /// told.
    ///
    /// Everything the user has watched becomes a change waiting for Stacks in
    /// the same transaction, last played last: see
    /// [`crate::repositories::WatchSyncRepository`].
    async fn activate(&self, link: Uuid, linked_at: DateTime<Utc>) -> Result<bool, DbErr>;

    /// The link with this id, unless it was ended.
    async fn find(&self, link: Uuid) -> Result<Option<StacksAccountLink>, DbErr>;

    /// The user's link, unless it was ended.
    async fn find_by_user(&self, user_id: Uuid) -> Result<Option<StacksAccountLink>, DbErr>;

    /// Ends the user's link and their pairing. What Stacks knows a link id of
    /// then waits in [`Self::untold`].
    async fn end_for_user(&self, user_id: Uuid, ended_at: DateTime<Utc>) -> Result<(), DbErr>;

    /// The ended links Stacks has yet to be told of, first ended first.
    async fn untold(&self) -> Result<Vec<Uuid>, DbErr>;

    /// Forgets everything about `link`: a link, one that was ended, or the
    /// pairing redeemed for it. Answers whether there was anything.
    async fn forget(&self, link: Uuid) -> Result<bool, DbErr>;

    /// Deletes the pairings that expired at or before `before`, and returns
    /// how many there were.
    async fn forget_expired(&self, before: DateTime<Utc>) -> Result<u64, DbErr>;
}

#[mutants::skip]
#[cfg(any(test, feature = "test-utils"))]
pub mod in_memory {
    use super::*;
    use parking_lot::Mutex;

    #[derive(Debug, Default)]
    pub struct InMemoryStacksLinkRepository(Mutex<State>);

    #[derive(Debug, Default)]
    struct State {
        /// Each with its code's hash.
        pairings: Vec<(String, StacksPairing)>,
        links: Vec<StacksAccountLink>,
        ended: Vec<Uuid>,
        activation_fails: bool,
    }

    impl InMemoryStacksLinkRepository {
        /// Whether `activate` fails from now on, as when the database is down.
        pub fn fail_activation(&self, fails: bool) {
            self.0.lock().activation_fails = fails;
        }

        /// Every active link.
        pub(crate) fn active(&self) -> Vec<StacksAccountLink> {
            self.0.lock().links.clone()
        }
    }

    impl State {
        fn end_pairing(&mut self, user_id: Uuid) {
            let mut ended = Vec::new();
            self.pairings.retain(|(_, pairing)| {
                let others = pairing.user_id != user_id;
                if !others {
                    ended.extend(pairing.redeemed.as_ref().map(|redeemed| redeemed.link));
                }
                others
            });
            self.ended.extend(ended);
        }

        fn end_links(&mut self, which: impl Fn(&StacksAccountLink) -> bool) {
            let (ended, kept) = std::mem::take(&mut self.links)
                .into_iter()
                .partition::<Vec<_>, _>(which);
            self.links = kept;
            self.ended.extend(ended.into_iter().map(|link| link.id));
        }

        fn pairing(&self, which: impl Fn(&StacksPairing) -> bool) -> Option<StacksPairing> {
            self.pairings
                .iter()
                .map(|(_, pairing)| pairing)
                .find(|pairing| which(pairing))
                .cloned()
        }
    }

    fn is_for(pairing: &StacksPairing, link: Uuid) -> bool {
        pairing.redeemed.as_ref().is_some_and(|it| it.link == link)
    }

    #[async_trait]
    impl StacksLinkRepository for InMemoryStacksLinkRepository {
        async fn begin_pairing(
            &self,
            pairing: NewStacksPairing,
            _now: DateTime<Utc>,
        ) -> Result<(), DbErr> {
            let NewStacksPairing {
                user_id,
                session_id,
                code_hash,
                expires_at,
            } = pairing;
            let mut state = self.0.lock();
            state.end_pairing(user_id);
            let begun = StacksPairing {
                user_id,
                session_id,
                expires_at,
                redeemed: None,
            };
            state.pairings.push((code_hash, begun));
            Ok(())
        }

        async fn pairing_by_code(&self, code_hash: &str) -> Result<Option<StacksPairing>, DbErr> {
            let state = self.0.lock();
            let found = state.pairings.iter().find(|(hash, _)| hash == code_hash);
            Ok(found.map(|(_, pairing)| pairing.clone()))
        }

        async fn pairing_of_user(&self, user_id: Uuid) -> Result<Option<StacksPairing>, DbErr> {
            Ok(self.0.lock().pairing(|pairing| pairing.user_id == user_id))
        }

        async fn pairing_by_link(&self, link: Uuid) -> Result<Option<StacksPairing>, DbErr> {
            Ok(self.0.lock().pairing(|pairing| is_for(pairing, link)))
        }

        async fn redeem(
            &self,
            code_hash: &str,
            redeemed: RedeemedPairing,
            now: DateTime<Utc>,
            expires_at: DateTime<Utc>,
        ) -> Result<Option<StacksPairing>, DbErr> {
            let mut state = self.0.lock();
            let link = redeemed.link;
            let taken = state.ended.contains(&link)
                || state.links.iter().any(|held| held.id == link)
                || state
                    .pairings
                    .iter()
                    .any(|(hash, pairing)| hash != code_hash && is_for(pairing, link));
            let found = state
                .pairings
                .iter_mut()
                .find(|(hash, pairing)| hash == code_hash && pairing.expires_at > now);
            let Some((_, pairing)) = found.filter(|_| !taken) else {
                return Ok(None);
            };
            if pairing.redeemed.is_none() {
                pairing.redeemed = Some(redeemed);
                pairing.expires_at = expires_at;
            }
            Ok(is_for(pairing, link).then(|| pairing.clone()))
        }

        async fn activate(&self, link: Uuid, linked_at: DateTime<Utc>) -> Result<bool, DbErr> {
            let mut state = self.0.lock();
            if state.activation_fails {
                return Err(DbErr::Custom("the database is down".to_owned()));
            }
            let held = state
                .pairings
                .iter()
                .position(|(_, pairing)| is_for(pairing, link));
            let Some(held) = held else {
                return Ok(false);
            };
            let (_, pairing) = state.pairings.remove(held);
            let user_id = pairing.user_id;
            let Some(RedeemedPairing { link: id, account }) = pairing.redeemed else {
                return Ok(false);
            };
            state.end_links(|held| held.user_id == user_id || held.account.id == account.id);
            state.links.push(StacksAccountLink {
                id,
                user_id,
                account,
                linked_at,
            });
            Ok(true)
        }

        async fn find(&self, link: Uuid) -> Result<Option<StacksAccountLink>, DbErr> {
            let state = self.0.lock();
            Ok(state.links.iter().find(|held| held.id == link).cloned())
        }

        async fn find_by_user(&self, user_id: Uuid) -> Result<Option<StacksAccountLink>, DbErr> {
            let state = self.0.lock();
            let found = state.links.iter().find(|held| held.user_id == user_id);
            Ok(found.cloned())
        }

        async fn end_for_user(&self, user_id: Uuid, _ended_at: DateTime<Utc>) -> Result<(), DbErr> {
            let mut state = self.0.lock();
            state.end_pairing(user_id);
            state.end_links(|held| held.user_id == user_id);
            Ok(())
        }

        async fn untold(&self) -> Result<Vec<Uuid>, DbErr> {
            Ok(self.0.lock().ended.clone())
        }

        async fn forget(&self, link: Uuid) -> Result<bool, DbErr> {
            let mut state = self.0.lock();
            let State {
                pairings,
                links,
                ended,
                activation_fails: _,
            } = &mut *state;
            let held = |pairings: &Vec<_>, links: &Vec<_>, ended: &Vec<_>| {
                pairings.len() + links.len() + ended.len()
            };
            let before = held(pairings, links, ended);
            pairings.retain(|(_, pairing)| !is_for(pairing, link));
            links.retain(|held| held.id != link);
            ended.retain(|held| *held != link);
            Ok(held(pairings, links, ended) < before)
        }

        async fn forget_expired(&self, before: DateTime<Utc>) -> Result<u64, DbErr> {
            let mut state = self.0.lock();
            let held = state.pairings.len();
            state
                .pairings
                .retain(|(_, pairing)| pairing.expires_at > before);
            Ok((held - state.pairings.len()) as u64)
        }
    }
}

#[cfg(test)]
mod contract_over_in_memory {
    use uuid::Uuid as FixtureUuid;

    use super::in_memory::InMemoryStacksLinkRepository;

    struct Fixture(InMemoryStacksLinkRepository);

    #[async_trait::async_trait]
    impl crate::repositories::contract::fixture::StacksLinkFixture for Fixture {
        fn repo(&self) -> &dyn StacksLinkRepository {
            &self.0
        }

        async fn new_session(&self) -> (FixtureUuid, FixtureUuid) {
            (FixtureUuid::new_v4(), FixtureUuid::new_v4())
        }
    }

    async fn setup() -> Fixture {
        Fixture(InMemoryStacksLinkRepository::default())
    }

    crate::stacks_link_repository_contract!(setup);
}
