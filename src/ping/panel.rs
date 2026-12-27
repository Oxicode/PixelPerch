//! The Ping tab: a card for each target, and one graph with both lines.

use std::collections::VecDeque;
use std::net::Ipv4Addr;

use super::probe::Probe;
use super::server;
use super::{Reading, Target};
use crate::config::Rgba;
use crate::events::AppEvent;
use crate::i18n::tr;
use crate::layout::RectF;
use crate::panels::{Ctx, Panel, PanelId};
use crate::ui::hit::{Action, HitRegion};
use crate::ui::painter::{Align, Painter, TextStyle};

/// Readings across the graph: a minute and a half.
const HISTORY: usize = 90;
/// Stands in the history for the time the tab was closed.
const CLOSED: f32 = f32::NAN;
const GAP: f32 = 8.0;
const RADIUS: f32 = 16.0;
const TILE_ALPHA: u8 = 0x12;
const CARD_H: f32 = 54.0;
const PAD: f32 = 12.0;
/// Room for the numbers left of the graph.
const AXIS_W: f32 = 38.0;
/// The graph's top is one of these (ms): the lowest that holds every reading.
const TOPS: [f32; 9] = [10.0, 20.0, 40.0, 60.0, 100.0, 200.0, 400.0, 600.0, 1000.0];

const GLYPH_AVERAGE: char = '\u{E9D9}';
const GLYPH_HIGHEST: char = '\u{E74A}';
const GLYPH_LOST: char = '\u{E711}';

const ROUTER_COLOR: Rgba = Rgba(0x4A, 0xDE, 0x80, 0xFF);
const DNS_COLOR: Rgba = Rgba(0xFB, 0xBF, 0x24, 0xFF);
const LOST_COLOR: Rgba = Rgba(0xF8, 0x71, 0x71, 0xFF);

#[derive(Default)]
struct Line {
    addr: Option<Ipv4Addr>,
    /// Oldest first; None where no answer came.
    past: VecDeque<Option<f32>>,
}

impl Line {
    fn push(&mut self, r: &Reading) {
        // Another router: its times have nothing to do with the old one's.
        if self.addr != r.addr && self.addr.is_some() && r.addr.is_some() {
            self.past.clear();
        }
        if r.addr.is_some() {
            self.addr = r.addr;
        }
        self.add(r.ms);
    }

    fn add(&mut self, v: Option<f32>) {
        if self.past.len() == HISTORY {
            self.past.pop_front();
        }
        self.past.push_back(v);
    }

    /// The tab was closed since the last reading.
    fn cut(&mut self) {
        if self.past.back().is_some_and(|v| !v.is_some_and(f32::is_nan)) {
            self.add(Some(CLOSED));
        }
    }

    fn answers(&self) -> impl Iterator<Item = f32> + '_ {
        self.past.iter().flatten().copied().filter(|ms| !ms.is_nan())
    }

    /// The average, the highest, and the share without an answer in percent.
    fn stats(&self) -> Option<(f32, f32, f32)> {
        let n = self.answers().count();
        if n == 0 {
            return None;
        }
        let sum: f32 = self.answers().sum();
        let lost = self.past.iter().filter(|v| v.is_none()).count();
        let lost = lost as f32 / (n + lost) as f32 * 100.0;
        Some((sum / n as f32, self.answers().fold(0.0, f32::max), lost))
    }

    /// The stretches with answers: how many readings ago each ended, and its values.
    fn runs(&self) -> Vec<(usize, Vec<f32>)> {
        let mut out: Vec<(usize, Vec<f32>)> = Vec::new();
        let mut open = false;
        for (i, v) in self.past.iter().enumerate() {
            let ago = self.past.len() - 1 - i;
            let v = v.filter(|ms| !ms.is_nan());
            match (v, open, out.last_mut()) {
                (Some(v), true, Some(run)) => {
                    run.0 = ago;
                    run.1.push(v);
                }
                (Some(v), ..) => out.push((ago, vec![v])),
                (None, ..) => {}
            }
            open = v.is_some();
        }
        out
    }
}

pub struct PingPanel {
    router: Line,
    /// Its address is the server asked.
    dns: Line,
    /// Only while the tab is open: closed, nobody is asked.
    probe: Option<Probe>,
}

/// "0.8", "12", "140": a decimal only while it says something.
fn short(ms: f32) -> String {
    if ms < 9.95 { format!("{ms:.1}") } else { format!("{ms:.0}") }
}

fn top_for(highest: f32) -> f32 {
    TOPS.into_iter().find(|t| highest <= *t).unwrap_or(TOPS[TOPS.len() - 1])
}

impl PingPanel {
    pub fn new() -> PingPanel {
        PingPanel::asking(server::USUAL)
    }

    /// With nothing measured yet.
    fn asking(server: Ipv4Addr) -> PingPanel {
        PingPanel { router: Line::default(), dns: Line { addr: Some(server), ..Line::default() }, probe: None }
    }

    fn push(&mut self, r: &Reading) {
        match r.target {
            Target::Router => self.router.push(r),
            // One asked before the address was changed is left out.
            Target::Dns if r.addr == self.dns.addr => self.dns.push(r),
            Target::Dns => {}
        }
    }

    fn tile(p: &mut Painter, r: RectF) {
        let c = p.theme.text;
        p.round_rect(r, RADIUS, Rgba(c.0, c.1, c.2, TILE_ALPHA));
    }

    fn draw_card(p: &mut Painter, r: RectF, name: &str, line: &Line, color: Rgba) {
        Self::tile(p, r);
        let theme = p.theme.clone();
        let inner = RectF { x: r.x + PAD, w: r.w - 2.0 * PAD, ..r };
        let soft = TextStyle { size: 11.0, color: theme.subtext, ..TextStyle::default() };
        let (now, unit, c) = match line.past.back() {
            Some(Some(ms)) if !ms.is_nan() => (short(*ms), " ms", theme.text),
            Some(None) => ("–".to_string(), "", LOST_COLOR),
            _ => ("…".to_string(), "", theme.subtext),
        };

        // Above: the name, and the time now.
        let row = RectF { y: r.y + 7.0, h: 22.0, ..inner };
        let big = TextStyle { size: 17.0, weight: 600, color: c, ..TextStyle::default() };
        let width = |p: &Painter, s: &str, st: &TextStyle| p.text_width(s, st).ceil() + 1.0;
        let unit_w = if unit.is_empty() { 0.0 } else { width(p, unit, &soft) + 1.0 };
        let now_w = width(p, &now, &big);
        let now_x = row.x + row.w - unit_w - now_w;
        p.text(&now, RectF { x: now_x, w: now_w, ..row }, &big);
        p.text(unit, RectF { x: now_x + now_w, y: row.y + 2.0, w: unit_w, ..row }, &soft);
        p.circle(row.x + 4.0, row.y + row.h / 2.0, 4.0, color);
        let bold = TextStyle { size: 12.5, weight: 600, color: theme.text, ..TextStyle::default() };
        let name_x = row.x + 14.0;
        let room = now_x - 4.0 - name_x;
        let name_w = width(p, name, &bold).min(room);
        p.text(name, RectF { x: name_x, w: name_w, ..row }, &bold);
        let after = name_x + name_w + 5.0;
        if let Some(a) = line.addr.map(|a| a.to_string()) {
            let w = width(p, &a, &soft);
            if after + w <= now_x - 4.0 {
                p.text(&a, RectF { x: after, y: row.y + 1.0, w, ..row }, &soft);
            }
        }

        // Below: the average, the highest and the lost ones, each with its icon.
        if !line.past.is_empty() {
            let (avg, max, lost) = line.stats().map_or(("–".into(), "–".into(), 100.0), |(a, m, l)| (short(a), short(m), l));
            let lost_color = if lost > 0.0 { LOST_COLOR } else { theme.subtext };
            let y = r.y + 30.0;
            let col = inner.w / 3.0;
            let parts = [(GLYPH_AVERAGE, avg, theme.subtext), (GLYPH_HIGHEST, max, theme.subtext), (GLYPH_LOST, format!("{lost:.0}%"), lost_color)];
            for (i, (glyph, words, c)) in parts.into_iter().enumerate() {
                let x = inner.x + i as f32 * col;
                p.icon(glyph, RectF { x, y, w: 12.0, h: 16.0 }, 10.0, c);
                p.text(&words, RectF { x: x + 15.0, y, w: col - 15.0, h: 16.0 }, &TextStyle { color: c, ..soft });
            }
        }
    }

    fn draw_graph(&self, p: &mut Painter, r: RectF) {
        Self::tile(p, r);
        let theme = p.theme.clone();
        let grid = Rgba(theme.text.0, theme.text.1, theme.text.2, 0x18);
        let plot = RectF { x: r.x + PAD + AXIS_W, y: r.y + PAD, w: r.w - 2.0 * PAD - AXIS_W, h: r.h - 2.0 * PAD };
        let top = top_for(self.router.answers().chain(self.dns.answers()).fold(0.0, f32::max));
        let label = TextStyle { size: 10.0, color: theme.subtext, align: Align::Right, ..TextStyle::default() };
        for part in [0.0, 0.5, 1.0] {
            let y = plot.y + plot.h * (1.0 - part);
            p.round_rect(RectF { y: y - 0.5, h: 1.0, ..plot }, 0.0, grid);
            p.text(&format!("{:.0} ms", top * part), RectF { x: r.x + 4.0, y: y - 7.0, w: AXIS_W + PAD - 10.0, h: 14.0 }, &label);
        }
        let step = plot.w / (HISTORY - 1) as f32;
        for (line, color) in [(&self.dns, DNS_COLOR), (&self.router, ROUTER_COLOR)] {
            for (ago, values) in line.runs() {
                let v: Vec<f32> = values.iter().map(|ms| (ms / top).min(1.0)).collect();
                let right = plot.x + plot.w - ago as f32 * step;
                p.area_chart_to(&v, HISTORY, plot, right, color, ago == 0);
                // One alone makes no line.
                if let [one] = v[..] {
                    p.circle(right, plot.y + plot.h * (1.0 - one), if ago == 0 { 2.4 } else { 1.2 }, color);
                }
            }
            // The internet answers past a router that doesn't: that one ignores pings.
            if line.stats().is_none() && self.dns.stats().is_some() {
                continue;
            }
            // A mark where nothing came back.
            for (i, _) in line.past.iter().enumerate().filter(|(_, v)| v.is_none()) {
                let x = plot.x + plot.w - (line.past.len() - 1 - i) as f32 * step;
                p.round_rect(RectF { x: x - 1.0, y: plot.y, w: 2.0, h: plot.h }, 1.0, Rgba(LOST_COLOR.0, LOST_COLOR.1, LOST_COLOR.2, 0x70));
            }
        }
        // A dashed line where the tab was closed.
        for (i, _) in self.dns.past.iter().enumerate().filter(|(_, v)| v.is_some_and(f32::is_nan)) {
            let x = plot.x + plot.w - (self.dns.past.len() - 1 - i) as f32 * step;
            for k in 0..(plot.h / 8.0).ceil() as usize {
                p.round_rect(RectF { x: x - 0.75, y: plot.y + k as f32 * 8.0, w: 1.5, h: 4.0 }, 0.75, Rgba(theme.text.0, theme.text.1, theme.text.2, 0x80));
            }
        }
    }
}

impl Panel for PingPanel {
    fn id(&self) -> PanelId {
        PanelId::Ping
    }

    fn on_open(&mut self, ctx: &mut Ctx) {
        let server = server::load(&server::file());
        if self.dns.addr != Some(server) {
            *self = PingPanel::asking(server);
        }
        self.router.cut();
        self.dns.cut();
        self.probe = Some(Probe::start(ctx.tx, server));
    }

    fn on_close(&mut self, _ctx: &mut Ctx) {
        self.probe = None;
    }

    fn draw(&mut self, p: &mut Painter, area: RectF, _hits: &mut Vec<HitRegion>) {
        let w = (area.w - GAP) / 2.0;
        let card = RectF { w, h: CARD_H, ..area };
        Self::draw_card(p, card, tr("Router"), &self.router, ROUTER_COLOR);
        Self::draw_card(p, RectF { x: area.x + w + GAP, ..card }, "DNS", &self.dns, DNS_COLOR);
        self.draw_graph(p, RectF { y: area.y + CARD_H + GAP, h: area.h - CARD_H - GAP, ..area });
    }

    fn on_action(&mut self, _a: &Action, _ctx: &mut Ctx) -> bool {
        false
    }

    fn on_event(&mut self, e: &AppEvent, _ctx: &mut Ctx) -> bool {
        let AppEvent::Ping(r) = e else { return false };
        // An answer may still come just after closing.
        if self.probe.is_none() {
            return false;
        }
        self.push(r);
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn reading(target: Target, addr: [u8; 4], ms: Option<f32>) -> Reading {
        Reading { target, addr: Some(Ipv4Addr::from(addr)), ms }
    }

    fn line(values: &[Option<f32>]) -> Line {
        Line { addr: None, past: values.iter().copied().collect() }
    }

    #[test]
    fn only_the_last_readings_are_kept() {
        let mut l = Line::default();
        for i in 0..HISTORY + 5 {
            l.push(&reading(Target::Dns, [1, 1, 1, 1], Some(i as f32)));
        }
        assert_eq!((l.past.len(), l.past[0]), (HISTORY, Some(5.0)));
    }

    #[test]
    fn another_router_starts_a_new_line_but_being_offline_does_not() {
        let mut l = Line::default();
        l.push(&reading(Target::Router, [192, 168, 1, 1], Some(1.0)));
        l.push(&Reading { target: Target::Router, addr: None, ms: None });
        l.push(&reading(Target::Router, [192, 168, 1, 1], Some(2.0)));
        assert_eq!(l.past, [Some(1.0), None, Some(2.0)]);
        l.push(&reading(Target::Router, [10, 0, 0, 1], Some(3.0)));
        assert_eq!(l.past, [Some(3.0)]);
    }

    #[test]
    fn a_lost_answer_counts_as_lost_and_breaks_the_line() {
        let l = line(&[Some(2.0), Some(4.0), None, Some(6.0)]);
        assert_eq!(l.stats(), Some((4.0, 6.0, 25.0)));
        assert_eq!(l.runs(), [(2, vec![2.0, 4.0]), (0, vec![6.0])]);
        assert_eq!(line(&[None]).stats(), None);
        assert!(line(&[None]).runs().is_empty());
    }

    #[test]
    fn time_closed_breaks_the_line_but_is_not_lost() {
        let mut l = line(&[Some(2.0), None]);
        l.cut();
        l.cut();
        l.add(Some(4.0));
        assert_eq!(l.past.len(), 4, "one cut, however often it was opened");
        assert_eq!(l.runs(), [(3, vec![2.0]), (0, vec![4.0])]);
        assert_eq!(l.stats().map(|(avg, max, lost)| (avg, max, lost.round())), Some((3.0, 4.0, 33.0)));
    }

    #[test]
    fn the_graph_is_as_high_as_its_highest_reading_needs() {
        assert_eq!([0.0, 10.0, 10.1, 5000.0].map(top_for), [10.0, 10.0, 20.0, 1000.0]);
    }

    #[test]
    fn an_answer_from_the_address_before_is_left_out() {
        let mut w = PingPanel::asking(Ipv4Addr::new(9, 9, 9, 9));
        w.push(&reading(Target::Dns, [1, 1, 1, 1], Some(5.0)));
        w.push(&reading(Target::Dns, [9, 9, 9, 9], Some(7.0)));
        assert_eq!(w.dns.past, [Some(7.0)]);
    }

    /// Made-up readings, as after a minute and a half.
    fn filled(server: Ipv4Addr) -> PingPanel {
        let mut w = PingPanel::asking(server);
        for i in 0..HISTORY {
            let t = i as f32;
            let ms = 27.0 + 4.0 * (t * 0.7).sin() + 3.0 * (t * 0.23).cos() + if i == 40 { 18.0 } else { 0.0 };
            w.push(&reading(Target::Router, [192, 168, 1, 1], Some(4.6 + (t * 0.9).sin().abs())));
            w.push(&Reading { target: Target::Dns, addr: Some(server), ms: (!(60..62).contains(&i)).then_some(ms) });
        }
        w
    }

    #[test]
    fn the_longest_address_fits_beside_its_time_at_the_narrowest() {
        let mut w = filled(Ipv4Addr::new(208, 167, 222, 222));
        crate::ui::painter::shot::take("ping-narrow", 468, 202, |p| {
            let room = (468.0 - GAP) / 2.0 - 2.0 * PAD;
            let st = |size, weight| TextStyle { size, weight, ..TextStyle::default() };
            let all = p.text_width("DNS", &st(12.5, 600)) + p.text_width("208.167.222.222", &st(11.0, 400)) + p.text_width("999", &st(17.0, 600)) + p.text_width(" ms", &st(11.0, 400));
            // The dot, the gaps, and the pixel each width is rounded up by.
            assert!(14.0 + all + 18.0 <= room, "{all} in {room}");
            w.draw(p, RectF { x: 0.0, y: 0.0, w: 468.0, h: 202.0 }, &mut Vec::new());
        });
    }

    #[test]
    #[ignore = "a picture"]
    fn picture_ping() {
        let mut w = filled(server::USUAL);
        crate::ui::painter::shot::tab(PanelId::Ping, |p, area, hits| w.draw(p, area, hits));
    }
}
