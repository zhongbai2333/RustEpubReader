//! Reading time for an already paginated floating page. The host owns the clock,
//! pause state and layout. Desktop accumulates rows once, mobile sends one page.
#[derive(Clone, Copy, Default)]
pub struct PageTiming {
    characters: u64,
    stops: u64,
}

impl PageTiming {
    /// Layout separators, indentation and inline image markers have no reading cost.
    pub fn add_text(&mut self, chars: impl Iterator<Item = char>) {
        for ch in chars {
            if ch.is_whitespace() || ch == '\u{fffc}' {
                continue;
            }
            self.characters += 1;
            if matches!(ch, '.' | '!' | '?' | '。' | '！' | '？') {
                self.stops += 1;
            }
        }
    }

    /// Zero image seconds means no pictures. Use one minimum per screen even
    /// when several images fit together. Manual turns defer just the next turn.
    pub fn delay_ms(self, speed: i32, image_seconds: i32, after_manual_turn: bool) -> u64 {
        let speed = speed.clamp(120, 900) as u64;
        let reading = (self.characters * 60_000).div_ceil(speed) + self.stops * 220;
        let picture = image_seconds.clamp(0, 30) as u64 * 1000;
        let minimum = if picture == 0 || self.characters > 0 {
            1500
        } else {
            0
        };
        reading.max(picture).max(minimum) + if after_manual_turn { 2500 } else { 0 }
    }
}

impl From<&str> for PageTiming {
    fn from(text: &str) -> Self {
        let mut page = Self::default();
        page.add_text(text.chars());
        page
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn layout_does_not_change_reading_time_or_manual_grace() {
        let mut rows = PageTiming::default();
        rows.add_text(" 读😀书。".chars());
        rows.add_text("第二行!".chars());
        let mobile = PageTiming::from("读😀书。\n\u{fffc}\u{3000}第二行!");
        assert_eq!(rows.delay_ms(300, 0, false), 2040);
        assert_eq!(mobile.delay_ms(300, 0, true), 4540);
        assert_eq!(mobile.delay_ms(300, 0, false), 2040);
        assert_eq!(PageTiming::from("短").delay_ms(900, 0, false), 1500);
    }

    #[test]
    fn illustrations_share_a_floor_without_cutting_off_text() {
        let art = PageTiming::from("\u{fffc}\n\u{fffc}");
        assert_eq!(art.delay_ms(300, 1, false), 1000);
        assert_eq!(art.delay_ms(300, 5, true), 7500);
        let mixed = PageTiming::from("12345678901\u{fffc}");
        assert_eq!(mixed.delay_ms(0, 5, false), 5500);
        assert_eq!(mixed.delay_ms(900, 5, false), 5000);
    }
}
