use std::sync::{
   PoisonError,
   RwLock,
};

pub use crate::rules::*;

static ACTIVE: RwLock<Option<(usize, Placement)>> = RwLock::new(None);

pub fn current(target: Target) -> Option<Rules> {
   let (_, placement) = (*ACTIVE.read().unwrap_or_else(PoisonError::into_inner))?;
   match target {
      Target::FocusedStream => Some(placement.stream),
      Target::FocusedParticipant => placement.participant,
   }
}

pub fn set(context: usize, placement: Placement) {
   *ACTIVE.write().unwrap_or_else(PoisonError::into_inner) = Some((context, placement));
}

pub fn clear(context: usize) {
   let mut active = ACTIVE.write().unwrap_or_else(PoisonError::into_inner);
   if active.is_some_and(|(owner, _)| owner == context) {
      *active = None;
   }
}
