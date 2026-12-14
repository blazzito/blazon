//! La pestaña de Claude: lo que pide Claude Code o, si no pide nada, una
//! pregunta rápida.

use anyhow::Result;
use blazon_core::{Rect, scale};

use super::face::Spot;
use crate::{
    claude::{
        View,
        hook::{Ask, Choice},
    },
    memo,
    panel::content::Row,
    render::{Font, Gpu, Painter},
    surface::Skin,
};

// Medidas en píxeles lógicos.
const LEFT: i32 = 6;
const RIGHT: i32 = 14;
const TOP: i32 = 12;
const INSET: i32 = 9;
const LINE: i32 = 18;
const BUTTON: i32 = 30;
const GAP: i32 = 10;
/// Lo más alto que se enseña de un comando; lo demás, con la rueda.
const DETAIL_MAX: i32 = 150;
const INPUT_MIN: i32 = 20;

/// Dónde se dibuja, en píxeles físicos.
#[derive(Clone, Copy)]
pub struct Sheet<'a> {
    pub gpu: &'a Gpu,
    pub dpi: u32,
    pub width: i32,
}

/// Lo que hay en la pestaña, con el origen en su esquina.
pub struct Talk {
    pub height: i32,
    /// Lo que no cabe de un comando y se ve con la rueda.
    pub hidden: i32,
    pub spots: Vec<(Rect, Spot)>,
    boxes: Vec<Rect>,
    texts: Vec<Text>,
    buttons: Vec<(Rect, &'static str, Spot)>,
    wide: Option<(Rect, String)>,
    input: Option<(Rect, Row)>,
}

struct Text {
    text: String,
    font: Font,
    area: Rect,
    opacity: f32,
    /// Fuera de ahí no se ve.
    clip: Option<Rect>,
}

impl Sheet<'_> {
    fn px(&self, logical: i32) -> i32 {
        scale(logical, self.dpi)
    }

    const fn scale(&self) -> f32 {
        self.dpi as f32 / 96.0
    }

    /// Donde cabe una fila de ese alto.
    fn row(&self, top: i32, height: i32) -> Rect {
        Rect {
            left: self.px(LEFT),
            top,
            right: self.width - self.px(RIGHT),
            bottom: top + height,
        }
    }

    /// Lo que se puede escribir a lo ancho.
    pub fn page(&self) -> memo::Page {
        memo::Page {
            scale: self.scale(),
            width: self.width - self.px(LEFT + RIGHT + INSET * 2),
        }
    }

    fn height(&self, text: &str) -> i32 {
        let memo::Page { scale, width } = self.page();
        self.gpu
            .paragraph_height(text, Font::Note, scale, width)
            .ceil() as i32
    }

    fn button(&self, label: &str) -> i32 {
        self.gpu.measure(label, Font::Choice, self.scale()).0.ceil() as i32 + self.px(28)
    }
}

impl Talk {
    /// `input` es lo que se está escribiendo, y `scroll`, lo que se ha subido
    /// el comando.
    pub fn new(sheet: Sheet, view: &View, input: Option<Row>, scroll: i32) -> Self {
        let mut talk = Self {
            height: 0,
            hidden: 0,
            spots: Vec::new(),
            boxes: Vec::new(),
            texts: Vec::new(),
            buttons: Vec::new(),
            wide: None,
            input: None,
        };
        match view.asks.first() {
            Some(ask) => talk.ask(sheet, ask, view.asks.len(), scroll),
            None => talk.chat(sheet, view, input),
        }
        talk
    }

    fn text(&mut self, text: impl Into<String>, font: Font, area: Rect, opacity: f32) {
        self.texts.push(Text {
            text: text.into(),
            font,
            area,
            opacity,
            clip: None,
        });
    }

    fn button(&mut self, area: Rect, label: &'static str, spot: Spot) {
        self.buttons.push((area, label, spot));
        self.spots.push((area, spot));
    }

    fn ask(&mut self, sheet: Sheet, ask: &Ask, count: usize, scroll: i32) {
        let line = sheet.px(LINE);
        let title = sheet.row(sheet.px(TOP), line);
        self.text(&ask.title, Font::Row, title, 1.0);

        let tall = sheet.height(&ask.detail);
        let inset = sheet.px(INSET);
        let shown = (tall + inset * 2).min(sheet.px(DETAIL_MAX));
        self.hidden = tall + inset * 2 - shown;
        let scroll = scroll.clamp(0, self.hidden);

        let mut about = format!("Claude Code · {}", ask.project);
        if count > 1 {
            about += &format!(" · 1 de {count}");
        }
        if self.hidden > scroll {
            about += " · sigue más abajo, usa la rueda";
        }
        let about_area = sheet.row(title.bottom, line);
        self.text(about, Font::Hint, about_area, 0.65);

        let area = sheet.row(about_area.bottom + sheet.px(8), shown);
        self.boxes.push(area);
        let top = area.top + inset - scroll;
        self.texts.push(Text {
            text: ask.detail.clone(),
            font: Font::Note,
            area: Rect {
                left: area.left + inset,
                top,
                right: area.right - inset,
                bottom: top + tall,
            },
            opacity: 1.0,
            clip: Some(area),
        });

        let row = sheet.row(area.bottom + sheet.px(GAP), sheet.px(BUTTON));
        let mut bottom = row.bottom;
        let there = Spot::Choice(Choice::There);
        if ask.there {
            let label = "Entendido, contesto en Claude Code";
            let right = row.left + sheet.button(label);
            self.button(Rect { right, ..row }, label, there);
        } else {
            let mut left = row.left;
            for (label, choice) in [("Permitir", Choice::Allow), ("Denegar", Choice::Deny)] {
                let right = left + sheet.button(label);
                self.button(Rect { left, right, ..row }, label, Spot::Choice(choice));
                left = right + sheet.px(8);
            }
            let label = "Contestar allí";
            let left = row.right - sheet.button(label);
            self.button(Rect { left, ..row }, label, there);
            // A medias no se entendería lo que se concede: entonces, allí.
            if let Some((name, _)) = &ask.always
                && sheet.button(name) <= row.width()
            {
                let area = sheet.row(row.bottom + sheet.px(8), sheet.px(BUTTON));
                bottom = area.bottom;
                self.wide = Some((area, name.clone()));
                self.spots.push((area, Spot::Choice(Choice::Always)));
            }
        }
        self.height = bottom + sheet.px(TOP);
    }

    fn chat(&mut self, sheet: Sheet, view: &View, input: Option<Row>) {
        let inset = sheet.px(INSET);
        let line = sheet.px(LINE);
        let wanted = match &input {
            Some(Row::Memo { text, .. }) => sheet.height(text),
            _ => 0,
        };
        let tall = wanted.max(sheet.px(INPUT_MIN));
        let area = sheet.row(sheet.px(TOP), tall + inset * 2);
        self.boxes.push(area);
        let inside = Rect {
            left: area.left + inset,
            top: area.top + inset,
            right: area.right - inset,
            bottom: area.bottom - inset,
        };
        self.spots.push((inside, Spot::Question));
        self.input = input.map(|row| (inside, row));
        let mut top = area.bottom + sheet.px(GAP);
        let narrow = |top, height| Rect {
            left: inside.left,
            right: inside.right,
            ..sheet.row(top, height)
        };

        let talk = &view.talk;
        if !talk.question.is_empty() {
            let question = talk.question.replace('\n', " ");
            self.text(question, Font::Hint, narrow(top, line), 0.6);
            top += line + sheet.px(4);
            let waiting = talk.thinking && talk.answer.is_empty();
            let answer = if waiting { "Pensando…" } else { &talk.answer };
            let tall = sheet.height(answer);
            let opacity = if waiting { 0.6 } else { 1.0 };
            self.text(answer, Font::Note, narrow(top, tall), opacity);
            top += tall + sheet.px(GAP);
            if !talk.thinking {
                let mut left = inside.left;
                let row = narrow(top, sheet.px(26));
                for (label, spot) in [("Copiar", Spot::Copy), ("Empezar otra", Spot::Restart)] {
                    let right = left + sheet.button(label);
                    self.button(Rect { left, right, ..row }, label, spot);
                    left = right + sheet.px(8);
                }
                top = row.bottom + sheet.px(GAP);
            }
        }
        for done in &view.finished {
            let mut text = format!("✓ {} ha terminado", done.project);
            if !done.text.is_empty() {
                text += &format!(": {}", done.text);
            }
            self.text(text, Font::Hint, narrow(top, line), 0.75);
            top += line + sheet.px(4);
        }
        if talk.question.is_empty() && view.finished.is_empty() {
            let hint = "Para dudas rápidas. Puede buscar en internet, pero no ve tus archivos.";
            self.text(hint, Font::Hint, narrow(top, line), 0.5);
            top += line;
        }
        self.height = top + sheet.px(4);
    }

    /// `hover` es lo que hay bajo el puntero.
    pub fn draw(
        &self,
        sheet: Sheet,
        painter: &Painter,
        skin: Skin,
        hover: Option<Spot>,
    ) -> Result<()> {
        let palette = skin.palette;
        let radius = sheet.px(8) as f32;
        for area in &self.boxes {
            painter.fill(*area, radius, palette.text, 0.07)?;
        }
        for part in &self.texts {
            let paint =
                || painter.label(&part.text, part.font, part.area, palette.text, part.opacity);
            match part.clip {
                Some(clip) => painter.clipped(clip, paint)?,
                None => paint()?,
            }
        }
        for (area, label, spot) in &self.buttons {
            let over = hover == Some(*spot);
            if *spot == Spot::Choice(Choice::Allow) {
                painter.fill(*area, radius, palette.accent, if over { 1.0 } else { 0.85 })?;
                painter.label(label, Font::Choice, *area, palette.background, 1.0)?;
            } else {
                painter.fill(*area, radius, palette.text, if over { 0.2 } else { 0.1 })?;
                painter.label(label, Font::Choice, *area, palette.text, 1.0)?;
            }
        }
        if let Some((area, label)) = &self.wide {
            let over = hover == Some(Spot::Choice(Choice::Always));
            painter.fill(*area, radius, palette.text, if over { 0.2 } else { 0.1 })?;
            painter.label(label, Font::Choice, *area, palette.text, 1.0)?;
        }
        if let Some((area, row)) = &self.input {
            self.draw_input(sheet, painter, skin, *area, row)?;
        }
        Ok(())
    }

    fn draw_input(
        &self,
        sheet: Sheet,
        painter: &Painter,
        skin: Skin,
        area: Rect,
        row: &Row,
    ) -> Result<()> {
        let Row::Memo {
            text,
            caret,
            selected,
            ..
        } = row
        else {
            return Ok(());
        };
        let palette = skin.palette;
        if *selected {
            painter.fill(area, sheet.px(4) as f32, palette.accent, 0.3)?;
        }
        if text.is_empty() {
            let hint = "Pregúntale algo a Claude";
            painter.label(hint, Font::Note, area, palette.text, 0.5)?;
        }
        painter.label(text, Font::Note, area, palette.text, 1.0)?;
        let Some(index) = caret else { return Ok(()) };
        let memo::Page { scale, width } = sheet.page();
        let (x, y, height) = sheet.gpu.caret_at(text, Font::Note, scale, width, *index);
        let (left, top) = (area.left + x.round() as i32, area.top + y.round() as i32);
        let line = Rect {
            left,
            top,
            right: left + sheet.px(2),
            bottom: top + height.round() as i32,
        };
        painter.fill(line, 0.0, palette.accent, 1.0)
    }
}
