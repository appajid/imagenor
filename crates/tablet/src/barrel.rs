//! Frame-latched pen side-button reports shared by the native Windows hook and portable tests.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Report {
    pub held: bool,
    pub pressed: bool,
    pub clicked: bool,
    pub at_contact: bool,
    pub tipless: bool,
}
#[derive(Clone, Copy, Debug, Default)]
pub struct Tracker {
    held: bool,
    since: u32,
    pressed: bool,
    clicked: bool,
    at_contact: bool,
    tipless: bool,
}
impl Tracker {
    pub const fn new() -> Self {
        Self { held: false, since: 0, pressed: false, clicked: false, at_contact: false, tipless: false }
    }
    pub fn observe(&mut self, held: bool, contact_start: bool, tipless: bool, time: u32) {
        self.pressed |= held && !self.held;
        self.clicked |= !held && self.held && time.wrapping_sub(self.since) <= 600;
        if held && !self.held {
            self.since = time;
        }
        self.at_contact |= held && contact_start;
        self.held = held;
        self.tipless = tipless;
    }
    pub fn held(&self) -> bool {
        self.held
    }
    /// Leaving range ends held state but preserves queued contacts and completed clicks.
    pub fn leave(&mut self) {
        self.held = false;
    }
    pub fn clear(&mut self) {
        *self = Self::new();
    }
    pub fn take(&mut self) -> Report {
        let report = Report { held: self.held, pressed: self.pressed, clicked: self.clicked, at_contact: self.at_contact, tipless: self.tipless };
        self.pressed = false;
        self.clicked = false;
        self.at_contact = false;
        report
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn quick_hover_click_is_latched_once() {
        let mut s = Tracker::new();
        s.observe(true, false, true, 0);
        s.observe(false, false, true, 0);
        let r = s.take();
        assert!(r.pressed && r.clicked && !r.held);
        assert_eq!(s.take(), Report { tipless: true, ..Default::default() });
    }
    #[test]
    fn contact_between_frames_keeps_barrel_for_raw_primary_events() {
        let mut s = Tracker::new();
        s.observe(true, true, false, 0);
        s.observe(false, false, true, 0);
        let r = s.take();
        assert!(r.at_contact && r.pressed && r.clicked);
        assert!(!s.take().at_contact);
    }
    #[test]
    fn held_barrel_survives_tip_lift_without_a_new_press() {
        let mut s = Tracker::new();
        s.observe(true, true, false, 0);
        s.take();
        s.observe(true, false, true, 0);
        let r = s.take();
        assert!(r.held && !r.pressed && !r.clicked);
    }
    #[test]
    fn real_tip_pressure_turns_hover_click_back_into_drag() {
        let mut s = Tracker::new();
        s.observe(true, true, true, 0);
        assert!(s.take().tipless);
        s.observe(true, true, false, 0);
        assert!(!s.take().tipless);
    }
    #[test]
    fn leaving_clears_latched_click_and_held_state() {
        let mut s = Tracker::new();
        s.observe(true, true, false, 0);
        s.clear();
        assert_eq!(s.take(), Report::default());
        assert!(!s.held());
    }
}

#[cfg(test)]
mod edge_tests {
    use super::*;
    #[test]
    fn long_holds_are_not_driver_clicks() {
        let mut s = Tracker::new();
        s.observe(true, false, true, 10);
        s.observe(false, false, true, 611);
        assert!(!s.take().clicked);
    }
    #[test]
    fn wrapping_message_clock_still_detects_short_click() {
        let mut s = Tracker::new();
        s.observe(true, false, true, u32::MAX - 10);
        s.observe(false, false, true, 10);
        assert!(s.take().clicked);
    }
    #[test]
    fn leave_keeps_a_queued_short_contact_once() {
        let mut s = Tracker::new();
        s.observe(true, true, false, 10);
        s.leave();
        let r = s.take();
        assert!(r.at_contact && r.pressed && !r.held && !r.clicked);
        assert!(!s.take().at_contact);
    }
}

#[cfg(test)]
mod coalesced_tests {
    use super::*;
    #[test]
    fn oldest_first_coalesced_frames_retain_short_click_and_contact() {
        let newest_first = [(false, false, true, 130), (true, true, false, 110), (true, false, true, 100)];
        let mut s = Tracker::new();
        for (held, down, tipless, time) in newest_first.into_iter().rev() {
            s.observe(held, down, tipless, time);
        }
        let report = s.take();
        assert!(report.pressed && report.clicked && report.at_contact && !report.held);
    }
}
