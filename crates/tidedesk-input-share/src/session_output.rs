//! Selects the Windows receiver backend when a session changes. The coordinator
//! calls switch_to only after the destination reports ready for this session.
use crate::{Input, Output};
use anyhow::Result;
use std::collections::BTreeSet;

#[derive(Clone, Copy, Eq, PartialEq)]
pub enum Destination {
    Login,
    Desktop,
}

pub struct SessionOutput<L, D> {
    login: L,
    desktop: D,
    destination: Destination,
    active: bool,
    keys: BTreeSet<u16>,
    buttons: BTreeSet<u8>,
    suppressed_keys: BTreeSet<u16>,
    suppressed_buttons: BTreeSet<u8>,
}

impl<L: Output, D: Output> SessionOutput<L, D> {
    pub fn new(login: L, desktop: D, destination: Destination) -> Self {
        Self {
            login,
            desktop,
            destination,
            active: false,
            keys: BTreeSet::new(),
            buttons: BTreeSet::new(),
            suppressed_keys: BTreeSet::new(),
            suppressed_buttons: BTreeSet::new(),
        }
    }
    fn current(&mut self) -> &mut dyn Output {
        match self.destination {
            Destination::Login => &mut self.login,
            Destination::Desktop => &mut self.desktop,
        }
    }
    pub fn switch_to(&mut self, next: Destination) -> Result<()> {
        if self.destination == next {
            return Ok(());
        }
        // A key held across sign-in is released on the old desktop. Wait for
        // physical key-up before accepting a repeat on the new desktop.
        self.release()?;
        self.current().route_changed(false);
        self.destination = next;
        let active = self.active;
        self.current().route_changed(active);
        Ok(())
    }
    fn release(&mut self) -> Result<()> {
        while let Some(key) = self.keys.first().copied() {
            self.current().apply(Input::Key(key, false))?;
            self.keys.remove(&key);
            self.suppressed_keys.insert(key);
        }
        while let Some(button) = self.buttons.first().copied() {
            self.current().apply(Input::Button(button, false))?;
            self.buttons.remove(&button);
            self.suppressed_buttons.insert(button);
        }
        self.current().apply(Input::Release)
    }
}

impl<L: Output, D: Output> Output for SessionOutput<L, D> {
    fn route_changed(&mut self, active: bool) {
        self.active = active;
        if !active {
            // receive_stream releases held input before issuing this callback.
            self.suppressed_keys.clear();
            self.suppressed_buttons.clear();
        }
        self.current().route_changed(active);
    }
    fn apply_moves(&mut self, movements: &[(i16, i16)]) -> Result<()> {
        if self.active {
            self.current().apply_moves(movements)?;
        }
        Ok(())
    }
    fn apply(&mut self, event: Input) -> Result<()> {
        if !self.active {
            return Ok(());
        }
        match event {
            Input::Key(k, down) if self.suppressed_keys.contains(&k) => {
                if !down {
                    self.suppressed_keys.remove(&k);
                }
                return Ok(());
            }
            Input::Button(b, down) if self.suppressed_buttons.contains(&b) => {
                if !down {
                    self.suppressed_buttons.remove(&b);
                }
                return Ok(());
            }
            Input::Release => return self.release(),
            _ => {}
        }
        self.current().apply(event)?;
        match event {
            Input::Key(k, true) => {
                self.keys.insert(k);
            }
            Input::Key(k, false) => {
                self.keys.remove(&k);
            }
            Input::Button(b, true) => {
                self.buttons.insert(b);
            }
            Input::Button(b, false) => {
                self.buttons.remove(&b);
            }
            _ => {}
        }
        Ok(())
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[derive(Default)]
    struct Sink(Vec<Input>);
    impl Output for Sink {
        fn apply(&mut self, event: Input) -> Result<()> {
            self.0.push(event);
            Ok(())
        }
    }
    #[test]
    fn routes_adjacent_motion_as_one_batch_only_while_active() -> Result<()> {
        #[derive(Default)]
        struct Batches(Vec<Vec<(i16, i16)>>);
        impl Output for Batches {
            fn apply(&mut self, event: Input) -> Result<()> {
                assert_eq!(event, Input::Release);
                Ok(())
            }
            fn apply_moves(&mut self, moves: &[(i16, i16)]) -> Result<()> {
                self.0.push(moves.to_vec());
                Ok(())
            }
        }
        let mut s = SessionOutput::new(Batches::default(), Batches::default(), Destination::Login);
        let moves = [(4, -2), (-1, 9)];
        s.apply_moves(&moves)?;
        s.route_changed(true);
        s.apply_moves(&moves)?;
        s.switch_to(Destination::Desktop)?;
        s.apply_moves(&moves)?;
        s.route_changed(false);
        s.apply_moves(&moves)?;
        assert_eq!(s.login.0, [moves]);
        assert_eq!(s.desktop.0, [moves]);
        Ok(())
    }
    #[test]
    fn held_input_is_released_once_across_login_and_lock() -> Result<()> {
        let mut s = SessionOutput::new(Sink::default(), Sink::default(), Destination::Login);
        s.route_changed(true);
        s.apply(Input::Key(42, true))?;
        s.apply(Input::Button(0, true))?;
        s.switch_to(Destination::Desktop)?;
        s.switch_to(Destination::Desktop)?;
        s.apply(Input::Key(42, true))?;
        s.apply(Input::Button(0, false))?;
        s.apply(Input::Key(42, false))?;
        s.apply(Input::Key(57, true))?;
        s.switch_to(Destination::Login)?;
        s.apply(Input::Key(57, false))?;
        s.apply(Input::Move(3, -1))?;
        assert_eq!(
            s.login.0,
            vec![
                Input::Key(42, true),
                Input::Button(0, true),
                Input::Key(42, false),
                Input::Button(0, false),
                Input::Release,
                Input::Move(3, -1)
            ]
        );
        assert_eq!(
            s.desktop.0,
            vec![Input::Key(57, true), Input::Key(57, false), Input::Release]
        );
        Ok(())
    }
}
