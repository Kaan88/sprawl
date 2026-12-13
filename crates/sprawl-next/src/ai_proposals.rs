//! The exact rule or cleaner shown at the point where the user clicks Approve or Dismiss.

use std::rc::Rc;

use mdshared_ui::controls::button::Kind;
use mdshared_ui::gfx::Rect;
use sprawl_advisor::memory::{CleanerProposal, Memory, Proposal};

use crate::kit::Kit;

#[derive(Clone, Debug, PartialEq)]
pub enum Item {
    Rule(Rc<Proposal>),
    Cleaner(Rc<CleanerProposal>),
}

#[derive(Clone, Debug, PartialEq)]
pub enum Decision {
    Approve(Item),
    Dismiss(Item),
}

impl Decision {
    pub fn is_approval(&self) -> bool { matches!(self, Self::Approve(_)) }

    pub fn apply(&self, memory: &mut Memory) -> Result<(), String> {
        self.apply_with(memory, Memory::approve, Memory::approve_cleaner)
    }

    fn apply_with(&self, memory: &mut Memory, approve_rule: impl FnOnce(&mut Memory, usize) -> Result<(), String>,
        approve_cleaner: impl FnOnce(&mut Memory, usize) -> Result<(), String>) -> Result<(), String> {
        let changed = "This proposal changed. Review the current proposal before deciding.";
        match self {
            Self::Approve(Item::Rule(p)) => {
                let i = memory.proposals.iter().position(|q| q == p.as_ref()).ok_or(changed)?;
                approve_rule(memory, i)
            }
            Self::Approve(Item::Cleaner(p)) => {
                let i = memory.cleaner_proposals.iter().position(|q| q == p.as_ref()).ok_or(changed)?;
                approve_cleaner(memory, i)
            }
            Self::Dismiss(Item::Rule(p)) => {
                let i = memory.proposals.iter().position(|q| q == p.as_ref()).ok_or(changed)?;
                memory.proposals.remove(i);
                Ok(())
            }
            Self::Dismiss(Item::Cleaner(p)) => {
                let i = memory.cleaner_proposals.iter().position(|q| q == p.as_ref()).ok_or(changed)?;
                memory.cleaner_proposals.remove(i);
                Ok(())
            }
        }
    }
}

pub fn buttons<H: Clone + PartialEq + std::fmt::Debug + From<Decision>>(k: &mut Kit<H>, view: Rect, y: f32, item: Item, disabled: bool) -> f32 {
    let x = view.x + 12.0;
    let mut left = x;
    let approve = k.button_w("Approve", None, Kind::Secondary);
    let dismiss = k.button_w("Dismiss", None, Kind::Secondary);
    let width = (view.w - 26.0).max(1.0);
    if approve + dismiss + 6.0 <= width {
        k.button_right_of(&mut left, y + 13.0, 26.0, "Approve", None, Kind::Secondary, Decision::Approve(item.clone()).into(), disabled);
        k.button_right_of(&mut left, y + 13.0, 26.0, "Dismiss", None, Kind::Secondary, Decision::Dismiss(item).into(), disabled);
        y + 34.0
    } else {
        k.button(Rect::new(x, y, approve.min(width), 26.0), "Approve", None, Kind::Secondary, Decision::Approve(item.clone()).into(), disabled);
        k.button(Rect::new(x, y + 30.0, dismiss.min(width), 26.0), "Dismiss", None, Kind::Secondary, Decision::Dismiss(item).into(), disabled);
        y + 64.0
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use sprawl_advisor::{Remedy, Risk};

    fn proposal() -> Proposal {
        Proposal {
            id: "local.sample".into(), title: "Sample app".into(), why: "Installer data".into(),
            paths: vec![r"C:\SprawlFixtures\Sample\cache".into()], risk: Risk::Amber,
            remedy: Remedy::Info, min_bytes: None,
        }
    }

    #[test]
    fn approval_never_uses_the_index_of_a_different_proposal() {
        let p = proposal();
        let clicked = Item::Rule(Rc::new(p.clone()));
        let mut m = Memory::fresh();
        m.proposals.push(Proposal { id: "local.first".into(), ..p.clone() });
        m.proposals.push(p);
        Decision::Approve(clicked.clone()).apply_with(&mut m, |m, i| {
            assert_eq!(i, 1);
            m.proposals.remove(i);
            Ok(())
        }, |_, _| panic!("no cleaner was approved")).unwrap();
        assert_eq!(m.proposals.len(), 1);
        assert!(Decision::Dismiss(clicked).apply(&mut m).is_err());
        assert_eq!(m.proposals[0].id, "local.first");
    }

    #[test]
    fn an_edit_between_draw_and_approval_requires_reviewing_it_again() {
        let p = proposal();
        let clicked = Item::Rule(Rc::new(p.clone()));
        let mut m = Memory::fresh();
        m.proposals.push(Proposal { why: "Changed".into(), ..p });
        let refuse = |_: &mut Memory, _: usize| panic!("a different proposal was approved");
        assert!(Decision::Approve(clicked.clone()).apply_with(&mut m, refuse, refuse).is_err());
        assert!(Decision::Dismiss(clicked).apply(&mut m).is_err());
        assert_eq!(m.proposals.len(), 1);
    }
}
