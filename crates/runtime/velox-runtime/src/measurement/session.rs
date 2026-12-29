//! A fixture manifest admits immutable session identities before fault injection.
use super::wire::key;
use crate::io_error;
use serde::{Deserialize, Serialize};
use std::{collections::BTreeMap, io};

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub(super) struct Session {
    pub session_id: String,
    pub source_id: u64,
    pub generation: u64,
    pub authority: String,
}

#[derive(Debug, PartialEq)]
pub(super) enum Transition {
    Current,
    Restart,
    Old,
}

pub(super) struct Sessions {
    admitted: BTreeMap<String, Session>,
    active: BTreeMap<u64, u64>,
}

impl Sessions {
    pub fn new(entries: Vec<Session>) -> io::Result<Self> {
        if !(1..=32).contains(&entries.len()) {
            return Err(io_error("invalid session count"));
        }
        let mut admitted = BTreeMap::new();
        let mut last = BTreeMap::new();
        for s in entries {
            if !key(&s.session_id)
                || s.authority != "fixture"
                || s.source_id == 0
                || s.generation == 0
                || last
                    .insert(s.source_id, s.generation)
                    .is_some_and(|prev| prev >= s.generation)
                || admitted.insert(s.session_id.clone(), s).is_some()
            {
                return Err(io_error("invalid or repeated fixture session"));
            }
        }
        Ok(Self {
            admitted,
            active: BTreeMap::new(),
        })
    }

    pub fn entries(&self) -> impl Iterator<Item = &Session> + '_ {
        self.admitted.values()
    }

    pub fn route(&mut self, s: &Session) -> io::Result<Transition> {
        if self.admitted.get(&s.session_id) != Some(s) {
            return Err(io_error("session differs from manifest"));
        }
        let current = self.active.entry(s.source_id).or_insert(s.generation);
        if *current > s.generation {
            return Ok(Transition::Old);
        }
        if *current < s.generation {
            *current = s.generation;
            return Ok(Transition::Restart);
        }
        Ok(Transition::Current)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn delayed_packets_cannot_move_a_session_backwards() {
        let a = Session {
            session_id: "A".into(),
            source_id: 7,
            generation: 1,
            authority: "fixture".into(),
        };
        let b = Session {
            session_id: "B".into(),
            generation: 2,
            ..a.clone()
        };
        let mut sessions = Sessions::new(vec![a.clone(), b.clone()]).unwrap();
        assert_eq!(sessions.route(&a).unwrap(), Transition::Current);
        let forged = Session {
            generation: 9,
            ..a.clone()
        };
        assert!(sessions.route(&forged).is_err());
        assert_eq!(sessions.route(&b).unwrap(), Transition::Restart);
        assert_eq!(sessions.route(&a).unwrap(), Transition::Old);
        assert_eq!(sessions.route(&b).unwrap(), Transition::Current);
        assert!(Sessions::new(vec![b, a]).is_err());
    }
}
