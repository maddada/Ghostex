//! The words on the card as they are spoken. Each fades in at its place and stays there: only a
//! word that Hex corrected changes, and the lines move up when a new one begins.

use std::time::{Duration, Instant};

use ghostex_hey_ghostex::words::{self, Part};
use ghostex_islands_core::spring::Spring;
use gpui::{
    App, BorderStyle, Bounds, Font, FontWeight, Hsla, Pixels, SharedString, TextAlign, TextRun,
    Window, fill, outline, point, px, rgb, size,
};

use super::card_motion::{moves, send};
use super::picture::INK;

pub(super) const LINE: f32 = 22.0;
pub(super) const MOST_LINES: usize = 4;
const TEXT: f32 = 15.0;
const SPACE: f32 = 4.5;
/// The number of something that was drawn.
pub(super) const BADGE: f32 = 17.0;
pub(super) const BADGE_TEXT: f32 = 11.0;
/// A picture without a number: a small frame.
const FRAME: (f32, f32) = (18.0, 13.0);
/// The first words wait until "I'm listening" is gone.
const FIRST_AFTER: Duration = Duration::from_millis(80);
const APPEARS: Duration = Duration::from_millis(200);
const GOES: Duration = Duration::from_millis(110);
const SHIFTS: Duration = Duration::from_millis(180);
/// Words that come together follow each other, the last one this much later at most.
const APART: Duration = Duration::from_millis(28);
const LAST_AFTER: Duration = Duration::from_millis(110);
/// The first line that is still there when more were said.
const OLD_LINE: f32 = 0.4;

#[derive(Clone, PartialEq)]
enum Piece {
    Word(SharedString),
    /// The number of something that was drawn.
    Mark(u32),
    /// A picture without a number.
    Picture,
    /// The user began a new line while typing.
    Break,
}

impl Piece {
    /// Hex adds a comma or a capital later: that is still the same word.
    fn same(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::Word(one), Self::Word(other)) => {
                let plain = |word: &SharedString| {
                    word.chars()
                        .filter(|letter| letter.is_alphanumeric())
                        .flat_map(char::to_lowercase)
                        .collect::<String>()
                };
                one == other || plain(one) == plain(other)
            }
            _ => self == other,
        }
    }
}

struct Token {
    piece: Piece,
    x: f32,
    line: usize,
    /// Where it was drawn before a correction moved it.
    from: f32,
    shifted: Instant,
    born: Instant,
}

impl Token {
    fn x_at(&self, now: Instant) -> f32 {
        let way = share(now.saturating_duration_since(self.shifted), SHIFTS);
        self.from + (self.x - self.from) * way
    }
}

fn share(age: Duration, whole: Duration) -> f32 {
    gpui::ease_out_quint()((age.as_secs_f32() / whole.as_secs_f32()).min(1.0))
}

/// A word to paint, from the corner of the words.
pub(super) struct Drawn {
    piece: Piece,
    x: f32,
    y: f32,
    shown: f32,
}

pub(super) struct Words {
    text: String,
    width: f32,
    tokens: Vec<Token>,
    /// Taken back or moved to another line, and since when.
    gone: Vec<(Token, Instant)>,
    lines: usize,
    /// How many lines are above the first one shown.
    scroll: Spring,
    moves_until: Instant,
}

impl Default for Words {
    fn default() -> Self {
        Self {
            text: String::new(),
            width: 0.0,
            tokens: Vec::new(),
            gone: Vec::new(),
            lines: 0,
            scroll: Spring::unit(0.0, moves()),
            moves_until: Instant::now(),
        }
    }
}

fn pieces(text: &str) -> Vec<Piece> {
    let mut pieces = Vec::new();
    for (index, line) in text.split('\n').enumerate() {
        pieces.extend((index > 0).then_some(Piece::Break));
        pieces.extend(words::parts(line).into_iter().map(|part| match part {
            Part::Word(word) => Piece::Word(word.into()),
            Part::Mark(number) => Piece::Mark(number),
            Part::Picture => Piece::Picture,
        }));
    }
    pieces
}

fn run(text: &str, font: Font, color: Hsla) -> TextRun {
    TextRun {
        len: text.len(),
        font,
        color,
        background_color: None,
        underline: None,
        strikethrough: None,
    }
}

fn badge_width(number: u32) -> f32 {
    if number > 9 { BADGE + 6.0 } else { BADGE }
}

impl Words {
    pub(super) fn is_empty(&self) -> bool {
        self.tokens.is_empty()
    }

    /// The lines that show.
    pub(super) fn lines(&self) -> usize {
        self.lines.clamp(1, MOST_LINES)
    }

    /// `at_once` for the words of another message, which don't flow out of these.
    pub(super) fn set(
        &mut self,
        text: &str,
        width: f32,
        at_once: bool,
        still: bool,
        now: Instant,
        window: &Window,
    ) {
        if self.text == text && self.width == width {
            return;
        }
        let new = pieces(text);
        let mut old: Vec<Option<Token>> = std::mem::take(&mut self.tokens)
            .into_iter()
            .map(Some)
            .collect();
        let had = old.len();
        let same = |at: usize, piece: &Piece| {
            old[at]
                .as_ref()
                .is_some_and(|token| token.piece.same(piece))
        };
        let most = had.min(new.len());
        let before = (0..most).take_while(|at| same(*at, &new[*at])).count();
        let after = (0..most - before)
            .take_while(|back| same(had - 1 - back, &new[new.len() - 1 - back]))
            .count();
        let was: Vec<Option<usize>> = new
            .iter()
            .enumerate()
            .map(|(at, piece)| {
                if at < before {
                    Some(at)
                } else if at >= new.len() - after {
                    Some(had - (new.len() - at))
                } else {
                    (at < had - after && same(at, piece)).then_some(at)
                }
            })
            .collect();
        let long_ago = now.checked_sub(APPEARS).unwrap_or(now);
        let coming = was.iter().filter(|was| was.is_none()).count().max(1) as u32;
        let apart = APART.min(LAST_AFTER / coming);
        let mut born = if still || at_once {
            long_ago
        } else if had == 0 {
            now + FIRST_AFTER
        } else {
            now
        };
        let font = window.text_style().font();
        let (mut x, mut line) = (0.0_f32, 0);
        for (piece, was) in new.into_iter().zip(was) {
            let wide = match &piece {
                Piece::Word(word) => {
                    let run = run(word, font.clone(), gpui::black());
                    let line =
                        window
                            .text_system()
                            .shape_line(word.clone(), px(TEXT), &[run], None);
                    f32::from(line.width)
                }
                Piece::Mark(number) => badge_width(*number),
                Piece::Picture => FRAME.0,
                Piece::Break => 0.0,
            };
            let breaks = piece == Piece::Break;
            if x > 0.0 && x + wide > width {
                (x, line) = (0.0, line + 1);
            }
            let kept = was.and_then(|at| old[at].take());
            let token = match kept {
                Some(token) if token.line == line => {
                    let from = if still { x } else { token.x_at(now) };
                    let shifted = if token.x == x { token.shifted } else { now };
                    Token {
                        from: if token.x == x { token.from } else { from },
                        piece,
                        x,
                        line,
                        shifted,
                        born: token.born,
                    }
                }
                kept => {
                    self.gone.extend(kept.map(|token| (token, now)));
                    let token = Token {
                        piece,
                        x,
                        line,
                        from: x,
                        shifted: long_ago,
                        born,
                    };
                    if born >= now {
                        born += apart;
                    }
                    token
                }
            };
            self.tokens.push(token);
            if breaks {
                (x, line) = (0.0, line + 1);
            } else {
                x += wide + SPACE;
            }
        }
        self.gone
            .extend(old.into_iter().flatten().map(|token| (token, now)));
        if still || at_once {
            self.gone.clear();
        }
        self.text = text.to_string();
        self.width = width;
        self.lines = if self.tokens.is_empty() { 0 } else { line + 1 };
        let above = self.lines.saturating_sub(MOST_LINES) as f32;
        send(&mut self.scroll, above, moves(), still || at_once);
        self.moves_until = now + FIRST_AFTER + LAST_AFTER + APPEARS;
    }

    pub(super) fn step(&mut self, dt: f32, now: Instant) -> bool {
        self.gone
            .retain(|(_, since)| now.saturating_duration_since(*since) < GOES);
        self.scroll.step(dt) || now < self.moves_until
    }

    /// What shows now.
    pub(super) fn drawn(&self, now: Instant) -> Vec<Drawn> {
        let scroll = self.scroll.value;
        let old_line = 1.0 - (1.0 - OLD_LINE) * scroll.min(1.0);
        let at = |token: &Token, shown: f32| {
            let y = (token.line as f32 - scroll) * LINE;
            // A line dims as it reaches the top and is gone when it is above it.
            let top = if y < 0.0 {
                old_line * (1.0 + y / LINE)
            } else {
                old_line + (1.0 - old_line) * (y / LINE).min(1.0)
            };
            let shown = shown * top.clamp(0.0, 1.0);
            (shown > 0.0 && y < LINE * (MOST_LINES + 1) as f32).then(|| Drawn {
                piece: token.piece.clone(),
                x: token.x_at(now),
                y,
                shown,
            })
        };
        let gone = self.gone.iter().filter_map(|(token, since)| {
            at(
                token,
                1.0 - share(now.saturating_duration_since(*since), GOES),
            )
        });
        let here = self.tokens.iter().filter_map(|token| {
            at(
                token,
                share(now.saturating_duration_since(token.born), APPEARS),
            )
        });
        gone.chain(here).collect()
    }
}

/// Paints `drawn` from the corner of `bounds`.
pub(super) fn paint(
    drawn: &[Drawn],
    ink: Hsla,
    bounds: Bounds<Pixels>,
    window: &mut Window,
    cx: &mut App,
) {
    let font = window.text_style().font();
    let scale = window.scale_factor();
    // Letters between two rows of pixels tremble while they move.
    let snap = |y: Pixels| px((f32::from(y) * scale).round() / scale);
    for one in drawn {
        let origin = point(bounds.left() + px(one.x), snap(bounds.top() + px(one.y)));
        match &one.piece {
            Piece::Break => {}
            Piece::Word(word) => {
                let run = run(word, font.clone(), ink.opacity(one.shown));
                let line = window
                    .text_system()
                    .shape_line(word.clone(), px(TEXT), &[run], None);
                let _ = line.paint(origin, px(LINE), TextAlign::Left, None, window, cx);
            }
            Piece::Picture => {
                let high = FRAME.1;
                let place = origin + point(px(0.0), px((LINE - high) / 2.0));
                let frame = Bounds::new(place, size(px(FRAME.0), px(high)));
                let color = Hsla::from(rgb(INK)).opacity(one.shown);
                window.paint_quad(
                    outline(frame, color, BorderStyle::Solid)
                        .border_widths(px(2.0))
                        .corner_radii(px(3.0)),
                );
            }
            Piece::Mark(number) => {
                let wide = badge_width(*number);
                let round = Bounds::new(
                    origin + point(px(0.0), px((LINE - BADGE) / 2.0)),
                    size(px(wide), px(BADGE)),
                );
                let color: Hsla = rgb(INK).into();
                window.paint_quad(
                    fill(round, color.opacity(one.shown)).corner_radii(px(BADGE / 2.0)),
                );
                let text: SharedString = number.to_string().into();
                let mut bold = font.clone();
                bold.weight = FontWeight::BOLD;
                let run = run(&text, bold, gpui::white().opacity(one.shown));
                let line = window
                    .text_system()
                    .shape_line(text, px(BADGE_TEXT), &[run], None);
                let left = origin.x + (px(wide) - line.width) / 2.0;
                let _ = line.paint(
                    point(left, round.top()),
                    px(BADGE),
                    TextAlign::Left,
                    None,
                    window,
                    cx,
                );
            }
        }
    }
}
