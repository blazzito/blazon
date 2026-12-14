//! Medidas y dibujo de las tarjetas de un panel.

use anyhow::Result;
use blazon_config::{Change, Style};
use blazon_core::{Rect, color::Rgb, scale};
use blazon_win::{
    media::{Media, MediaCommand},
    tray::TrayIcon,
};

use super::{
    content::{Card, Command, Field, Kind, Month, Picture, Row, Target},
    controls, designs,
};
use crate::{
    render::{Font, Gpu, Painter},
    settings::Act,
    surface::Skin,
};

// Medidas en píxeles lógicos.
const GAP: i32 = 8;
const CARD_PADDING: i32 = 12;
const HEADER: i32 = 34;
const SWITCH: (i32, i32) = (36, 20);
const RAIL: i32 = 8;
const CAP: (i32, i32) = (14, 24);
const PICTURE: i32 = 24;
const COVER: i32 = 56;
const MEDIA_BUTTON: i32 = 34;
const MONTH_HEADER: i32 = 36;
const WEEKDAYS: i32 = 24;
const DAY: i32 = 32;
const TRAY_CELL: i32 = 44;
const TRAY_COLUMNS: i32 = 6;
const TRAY_TIP: i32 = 26;
/// Lo más que ocupa la vista previa de un escritorio.
const PREVIEW: (i32, i32) = (396, 150);
const PREVIEW_LABEL: i32 = 30;
const PREVIEW_GAP: i32 = 12;

const WHITE: Rgb = Rgb {
    r: 1.0,
    g: 1.0,
    b: 1.0,
};
const BLACK: Rgb = Rgb {
    r: 0.0,
    g: 0.0,
    b: 0.0,
};

/// Lo que rodea a las tarjetas, en píxeles lógicos.
#[derive(Clone, Copy, Debug)]
pub struct Frame {
    pub padding: i32,
    /// De cada tarjeta.
    pub radius: i32,
    /// Las secciones van sin fondo.
    pub bare: bool,
}

impl Default for Frame {
    fn default() -> Self {
        Self {
            padding: 10,
            radius: 8,
            bare: false,
        }
    }
}

/// Lo que un texto no puede ocupar a lo ancho.
pub fn sides(dpi: u32, frame: Frame) -> i32 {
    scale(frame.padding + CARD_PADDING, dpi) * 2
}

/// Zona que responde al ratón.
#[derive(Clone, Debug)]
pub struct Hit {
    pub area: Rect,
    pub action: HitAction,
}

#[derive(Clone, Debug)]
pub enum HitAction {
    Run(Command),
    /// `rail` es el recorrido del control.
    Slide {
        target: Target,
        rail: Rect,
        percent: u32,
    },
    Tray(TrayIcon),
    /// Texto de una nota.
    Write,
    /// Un campo de los ajustes.
    Edit(Field),
}

pub const fn width(kind: Kind) -> i32 {
    match kind {
        Kind::Sound | Kind::Connections => 360,
        Kind::Calendar => 312,
        Kind::Tray => TRAY_CELL * TRAY_COLUMNS + (10 + CARD_PADDING) * 2,
        Kind::Desktops => PREVIEW.0 + (10 + CARD_PADDING) * 2,
        Kind::Widgets => 280,
    }
}

/// Dónde queda cada cosa. Las coordenadas son las de la ventana, sin contar el
/// desplazamiento de la lista.
pub struct Layout {
    cards: Vec<(Card, Rect, Vec<Rect>)>,
    pub hits: Vec<Hit>,
    pub height: i32,
    dpi: u32,
    frame: Frame,
}

impl Layout {
    /// `width` va en píxeles físicos.
    pub fn new(cards: Vec<Card>, width: i32, dpi: u32, frame: Frame) -> Self {
        let padding = frame.padding;
        let px = |logical| scale(logical, dpi);
        let mut layout = Self {
            cards: Vec::new(),
            hits: Vec::new(),
            height: 0,
            dpi,
            frame,
        };
        let mut top = px(padding);
        for card in cards {
            let start = top;
            top += px(if card.title.is_empty() { 8 } else { HEADER });
            let mut rows = Vec::new();
            for row in &card.rows {
                let area = Rect {
                    left: px(padding + CARD_PADDING),
                    top,
                    right: width - px(padding + CARD_PADDING),
                    bottom: top + px(height(row)),
                };
                layout.add_hits(row, area);
                rows.push(area);
                top = area.bottom;
            }
            top += px(8);
            let area = Rect {
                left: px(padding),
                top: start,
                right: width - px(padding),
                bottom: top,
            };
            if let Some((_, command)) = &card.switch {
                layout.hits.push(Hit {
                    area: layout.switch(area),
                    action: HitAction::Run(command.clone()),
                });
            }
            top += px(GAP);
            layout.cards.push((card, area, rows));
        }
        layout.height = top - px(GAP) + px(padding);
        layout
    }

    fn add_hits(&mut self, row: &Row, area: Rect) {
        match row {
            Row::Media(_) | Row::Cover(_) => {
                let buttons = if matches!(row, Row::Cover(_)) {
                    self.cover_buttons(area)
                } else {
                    self.row_buttons(area)
                };
                let commands = [
                    MediaCommand::Previous,
                    MediaCommand::Toggle,
                    MediaCommand::Next,
                ];
                for (area, command) in buttons.into_iter().zip(commands) {
                    self.hits.push(Hit {
                        area,
                        action: HitAction::Run(Command::Media(command)),
                    });
                }
            }
            Row::Slider {
                target, percent, ..
            } => {
                self.hits.push(Hit {
                    area: self.picture(area).inset(-self.px(4)),
                    action: HitAction::Run(Command::Mute(target.clone())),
                });
                let rail = self.rail(area);
                self.hits.push(Hit {
                    // También a los lados: es fácil pasarse al ir a un extremo.
                    area: rail.inset(-self.px(CAP.1 - RAIL) / 2),
                    action: HitAction::Slide {
                        target: target.clone(),
                        rail,
                        percent: *percent,
                    },
                });
            }
            Row::Choice {
                command: Some(command),
                ..
            } => self.hits.push(Hit {
                area,
                action: HitAction::Run(command.clone()),
            }),
            Row::Month(_) => {
                let [previous, title, next] = self.month_header(area);
                let steps = [(previous, -1), (title, 0), (next, 1)];
                self.hits.extend(steps.map(|(area, months)| Hit {
                    area,
                    action: HitAction::Run(Command::Month(months)),
                }));
            }
            Row::Tray(icons) => {
                for (index, icon) in icons.iter().enumerate() {
                    self.hits.push(Hit {
                        area: self.tray_cell(area, index),
                        action: HitAction::Tray(icon.clone()),
                    });
                }
            }
            Row::Space {
                index, removable, ..
            } => {
                // Va primero: está dentro de la otra.
                if *removable {
                    self.hits.push(Hit {
                        area: self.preview_close(area),
                        action: HitAction::Run(Command::RemoveDesktop(*index)),
                    });
                }
                self.hits.push(Hit {
                    area: Rect {
                        bottom: area.bottom - self.px(PREVIEW_GAP),
                        ..area
                    },
                    action: HitAction::Run(Command::Desktop(*index)),
                });
            }
            Row::Memo { .. } => self.hits.push(Hit {
                area,
                action: HitAction::Write,
            }),
            Row::Chips {
                name,
                chips,
                columns,
            } => {
                for (index, chip) in chips.iter().enumerate() {
                    let cell = self.chip(name, area, index, *columns);
                    self.act(cell, &chip.act);
                }
            }
            Row::Switch { act, .. } => self.act(area, act),
            Row::Swatches(swatches) => {
                for (index, swatch) in swatches.iter().enumerate() {
                    self.act(self.swatch(area, index), &swatch.act);
                }
            }
            Row::Gallery(samples) => {
                for (index, sample) in samples.iter().enumerate() {
                    let change = Change::own("", "theme", sample.name.as_str());
                    self.act(self.tile(area, index), &Act::Set(change));
                }
            }
            Row::Knob(dial) => self.hits.push(Hit {
                // Toda la fila: el recorrido es fino.
                area: Rect {
                    top: area.top + self.px(20),
                    ..area
                },
                action: HitAction::Slide {
                    target: Target::Knob(dial.knob),
                    rail: self.groove(area),
                    percent: (dial.part * 100.0).round() as u32,
                },
            }),
            Row::Field(entry) => self.hits.push(Hit {
                area: self.entry(area),
                action: HitAction::Edit(entry.field),
            }),
            Row::Choice { command: None, .. }
            | Row::Meter { .. }
            | Row::Note(_)
            | Row::Clock { .. }
            | Row::Digits { .. }
            | Row::Dial { .. }
            | Row::Sun { .. }
            | Row::Hands { .. }
            | Row::Arcs(_)
            | Row::Rings(_) => {}
        }
    }

    fn act(&mut self, area: Rect, act: &Act) {
        self.hits.push(Hit {
            area,
            action: HitAction::Run(Command::Act(act.clone())),
        });
    }

    /// `hover` es una posición de `hits`.
    pub fn draw(
        &self,
        gpu: &Gpu,
        painter: &Painter,
        Skin { palette, style }: Skin,
        scroll: i32,
        hover: Option<usize>,
    ) -> Result<()> {
        let hover = hover.and_then(|index| self.hits.get(index));
        for (card, area, rows) in &self.cards {
            let look = Look {
                layout: self,
                gpu,
                painter,
                style,
                text: palette.text,
                back: palette.background,
                tone: palette.tone(card.turn),
                end: palette.second.unwrap_or_else(|| palette.tone(card.turn)),
                hover: hover.map(|hit| hit.area),
                scroll,
            };
            look.card(card, *area)?;
            for (row, area) in card.rows.iter().zip(rows) {
                look.row(row, *area)?;
            }
        }
        Ok(())
    }

    /// Dónde va la vista previa de cada escritorio.
    pub fn previews(&self) -> impl Iterator<Item = Rect> {
        self.cards.iter().flat_map(|(card, _, areas)| {
            let rows = card.rows.iter().zip(areas);
            rows.filter_map(|(row, area)| match row {
                Row::Space { screen, .. } => Some(self.preview(*area, *screen)),
                _ => None,
            })
        })
    }

    fn preview(&self, row: Rect, screen: Rect) -> Rect {
        let (width, height) = preview_size(screen);
        let left = row.left + (row.width() - self.px(width)) / 2;
        Rect {
            left,
            top: row.top,
            right: left + self.px(width),
            bottom: row.top + self.px(height),
        }
    }

    fn preview_close(&self, row: Rect) -> Rect {
        let side = self.px(PREVIEW_LABEL);
        let bottom = row.bottom - self.px(PREVIEW_GAP);
        Rect {
            left: row.right - side,
            top: bottom - side,
            right: row.right,
            bottom,
        }
    }

    fn switch(&self, card: Rect) -> Rect {
        let (width, height) = (self.px(SWITCH.0), self.px(SWITCH.1));
        let right = card.right - self.px(CARD_PADDING);
        let top = card.top + (self.px(HEADER) - height) / 2 + self.px(1);
        Rect {
            left: right - width,
            top,
            right,
            bottom: top + height,
        }
    }

    /// Icono de una fila, a la izquierda.
    fn picture(&self, row: Rect) -> Rect {
        let side = self.px(PICTURE);
        let top = row.top + (row.height() - side) / 2;
        Rect {
            left: row.left,
            top,
            right: row.left + side,
            bottom: top + side,
        }
    }

    fn rail(&self, row: Rect) -> Rect {
        let top = row.top + self.px(32);
        let end = self.px(CAP.0 / 2);
        Rect {
            left: row.left + self.px(PICTURE + 12) + end,
            top,
            right: row.right - end,
            bottom: top + self.px(RAIL),
        }
    }

    fn row_buttons(&self, row: Rect) -> [Rect; 3] {
        let side = self.px(MEDIA_BUTTON);
        let top = row.top + (self.px(COVER) - side) / 2;
        [3, 2, 1].map(|place| Rect {
            left: row.right - side * place,
            top,
            right: row.right - side * (place - 1),
            bottom: top + side,
        })
    }

    fn month_header(&self, row: Rect) -> [Rect; 3] {
        let side = self.px(MONTH_HEADER);
        let bottom = row.top + side;
        let (left, right) = (row.left + side, row.right - side);
        [(row.left, left), (left, right), (right, row.right)].map(|(left, right)| Rect {
            left,
            top: row.top,
            right,
            bottom,
        })
    }

    fn tray_cell(&self, row: Rect, index: usize) -> Rect {
        let side = self.px(TRAY_CELL);
        let left = row.left + side * (index as i32 % TRAY_COLUMNS);
        let top = row.top + side * (index as i32 / TRAY_COLUMNS);
        Rect {
            left,
            top,
            right: left + side,
            bottom: top + side,
        }
    }

    pub fn px(&self, logical: i32) -> i32 {
        scale(logical, self.dpi)
    }
}

/// Con la forma de la pantalla, en píxeles lógicos.
fn preview_size(screen: Rect) -> (i32, i32) {
    let (width, height) = (screen.width().max(1), screen.height().max(1));
    let tall = PREVIEW.0 * height / width;
    if tall <= PREVIEW.1 {
        (PREVIEW.0, tall)
    } else {
        (PREVIEW.1 * width / height, PREVIEW.1)
    }
}

/// Alto lógico de una fila.
fn height(row: &Row) -> i32 {
    match row {
        Row::Media(_) => COVER + 8,
        Row::Slider { .. } => 52,
        Row::Choice { .. } => 36,
        Row::Meter { .. } => 38,
        Row::Month(_) => MONTH_HEADER + WEEKDAYS + DAY * 6,
        Row::Tray(icons) => {
            TRAY_CELL * (icons.len() as i32 + TRAY_COLUMNS - 1).div_euclid(TRAY_COLUMNS) + TRAY_TIP
        }
        Row::Space { screen, .. } => preview_size(*screen).1 + PREVIEW_LABEL + PREVIEW_GAP,
        Row::Note(_) => 32,
        Row::Clock { .. } => 108,
        Row::Digits { .. } => designs::DIGITS,
        Row::Dial { .. } | Row::Sun { .. } | Row::Hands { .. } => designs::DIAL,
        Row::Arcs(_) => designs::ARCS,
        Row::Rings(_) => designs::RINGS,
        Row::Cover(_) => designs::COVER_ROW,
        Row::Memo { height, .. } => *height,
        Row::Chips {
            name,
            chips,
            columns,
        } => controls::chips_height(name, chips.len(), *columns),
        Row::Switch { .. } => controls::SWITCH_ROW,
        Row::Swatches(_) => controls::SWATCH,
        Row::Gallery(samples) => controls::gallery_height(samples.len()),
        Row::Knob(_) => controls::KNOB,
        Row::Field(_) => controls::FIELD,
    }
}

/// Dibuja las filas de una tarjeta con su color.
pub struct Look<'a> {
    pub layout: &'a Layout,
    pub gpu: &'a Gpu,
    pub painter: &'a Painter<'a>,
    pub style: &'a Style,
    pub text: Rgb,
    /// Color del fondo del tema.
    pub back: Rgb,
    pub tone: Rgb,
    /// Donde acaban los degradados que empiezan en `tone`.
    pub end: Rgb,
    pub hover: Option<Rect>,
    scroll: i32,
}

impl Look<'_> {
    pub fn px(&self, logical: i32) -> i32 {
        self.layout.px(logical)
    }

    pub fn scale(&self) -> f32 {
        self.layout.dpi as f32 / 96.0
    }

    /// De las coordenadas de la lista a las de la ventana.
    pub const fn at(&self, area: Rect) -> Rect {
        Rect {
            top: area.top - self.scroll,
            bottom: area.bottom - self.scroll,
            ..area
        }
    }

    pub fn hovers(&self, area: Rect) -> bool {
        self.hover == Some(area)
    }

    /// Línea de color arriba y el mismo color que se apaga hacia abajo.
    fn card(&self, card: &Card, area: Rect) -> Result<()> {
        if self.layout.frame.bare {
            return match card.title {
                "" => Ok(()),
                title => {
                    let inside = Rect {
                        left: area.left + self.px(CARD_PADDING),
                        right: area.right - self.px(CARD_PADDING),
                        ..area
                    };
                    self.bare_title(title, inside)
                }
            };
        }
        let round = if self.style.brackets {
            0
        } else {
            self.layout.frame.radius
        };
        let radius = self.px(round) as f32;
        let visible = self.at(area);
        self.painter.fill(visible, radius, self.text, 0.05)?;
        let tone = self.tone;
        if card.title.is_empty() {
            return Ok(());
        }
        let line = self.px(3) as f32 / area.height() as f32;
        // El fundido acaba a la misma altura en todas, sea cual sea su tamaño.
        let fade = (self.px(90) as f32 / area.height() as f32).clamp(line + 0.01, 1.0);
        self.painter.gradient(
            visible,
            radius,
            &[
                (0.0, tone, 1.0),
                (line, tone, 1.0),
                (line, tone, 0.14),
                (fade, tone, 0.03),
            ],
        )?;
        let title = Rect {
            left: visible.left + self.px(CARD_PADDING),
            top: visible.top + self.px(3),
            bottom: visible.top + self.px(HEADER),
            ..visible
        };
        let text = card.title.to_uppercase();
        self.painter.label(&text, Font::Heading, title, tone, 1.0)?;
        if let Some((on, _)) = card.switch {
            self.switch(on, self.layout.switch(area))?;
        }
        Ok(())
    }

    fn switch(&self, on: bool, area: Rect) -> Result<()> {
        let hover = if self.hovers(area) { 0.12 } else { 0.0 };
        self.switch_at(on, self.at(area), hover)
    }

    /// `hover` es lo que se aclara.
    pub fn switch_at(&self, on: bool, area: Rect, hover: f32) -> Result<()> {
        let radius = area.height() as f32 / 2.0;
        let (color, opacity) = if on {
            (self.tone, 0.85 + hover)
        } else {
            (self.text, 0.18 + hover)
        };
        self.painter.fill(area, radius, color, opacity)?;
        let inside = area.inset(self.px(3));
        let side = inside.height();
        let left = if on { inside.right - side } else { inside.left };
        let knob = Rect {
            left,
            right: left + side,
            ..inside
        };
        self.painter.fill(knob, side as f32 / 2.0, WHITE, 0.95)
    }

    fn row(&self, row: &Row, area: Rect) -> Result<()> {
        match row {
            Row::Media(media) => self.media(media, area),
            Row::Slider {
                picture,
                name,
                percent,
                muted,
                ..
            } => self.slider(picture, name, *percent, *muted, area),
            Row::Choice {
                symbol,
                name,
                detail,
                active,
                ..
            } => self.choice(*symbol, name, detail, *active, area),
            Row::Meter {
                name,
                detail,
                percent,
            } => self.meter(name, detail, *percent, area),
            Row::Month(month) => self.month(month, area),
            Row::Tray(icons) => self.tray(icons, area),
            Row::Space {
                name,
                detail,
                current,
                removable,
                screen,
                ..
            } => {
                let preview = self.layout.preview(area, *screen);
                self.space(name, detail, *current, *removable, preview, area)
            }
            Row::Clock { time, date } => {
                let visible = self.at(area);
                let middle = visible.top + self.px(76);
                let above = Rect {
                    bottom: middle,
                    ..visible
                };
                let below = Rect {
                    top: middle,
                    ..visible
                };
                self.painter
                    .label(time, Font::Time, above, self.text, 1.0)?;
                self.painter
                    .label(date, Font::Strong, below, self.tone, 1.0)
            }
            Row::Digits { time, date } => self.digits(time, date, area),
            Row::Dial { time, date, minute } => self.dial(time, date, *minute, area),
            Row::Arcs(gauges) => self.arcs(gauges, area),
            Row::Rings(gauges) => self.rings(gauges, area),
            Row::Cover(media) => self.cover(media, area),
            Row::Sun { time, date } => self.sun(time, date, area),
            Row::Hands { hour, minute, date } => self.hands(*hour, *minute, date, area),
            Row::Memo {
                text,
                caret,
                selected,
                ..
            } => self.memo(text, *caret, *selected, area),
            Row::Chips {
                name,
                chips,
                columns,
            } => self.chips(name, chips, *columns, area),
            Row::Switch { name, on, .. } => self.toggle(name, *on, area),
            Row::Swatches(swatches) => self.swatches(swatches, area),
            Row::Gallery(samples) => self.gallery(samples, area),
            Row::Knob(dial) => self.knob(dial, area),
            Row::Field(entry) => self.field(entry, area),
            Row::Note(text) => self
                .painter
                .label(text, Font::Hint, self.at(area), self.text, 0.65),
        }
    }

    fn memo(&self, text: &str, caret: Option<u32>, selected: bool, area: Rect) -> Result<()> {
        let visible = self.at(area);
        if selected {
            let radius = self.px(4) as f32;
            self.painter.fill(visible, radius, self.tone, 0.3)?;
        }
        if text.is_empty() && caret.is_none() {
            let hint = "Pulsa para escribir";
            return self
                .painter
                .label(hint, Font::Note, visible, self.text, 0.5);
        }
        self.painter
            .label(text, Font::Note, visible, self.text, 1.0)?;
        let Some(index) = caret else { return Ok(()) };
        let scale = self.layout.dpi as f32 / 96.0;
        let (x, y, height) = self
            .gpu
            .caret_at(text, Font::Note, scale, visible.width(), index);
        let left = visible.left + x.round() as i32;
        let top = visible.top + y.round() as i32;
        let line = Rect {
            left,
            top,
            right: left + self.px(2),
            bottom: top + height.round() as i32,
        };
        self.painter.fill(line, 0.0, self.tone, 1.0)
    }

    fn media(&self, media: &Media, area: Rect) -> Result<()> {
        let visible = self.at(area);
        let side = self.px(COVER);
        let cover = Rect {
            right: visible.left + side,
            bottom: visible.top + side,
            ..visible
        };
        match &media.cover {
            Some(image) => {
                let tint = self.style.tinted.then_some(self.tone);
                let radius = if self.style.brackets { 0 } else { self.px(6) };
                self.painter.picture(image, cover, radius as f32, tint)?;
            }
            None => {
                let radius = self.px(6) as f32;
                self.painter.fill(cover, radius, self.tone, 0.18)?;
                self.painter.glyph('\u{E8D6}', cover, self.tone)?;
            }
        }
        self.places(media, cover)?;
        let buttons = self.layout.row_buttons(area);
        let middle = visible.top + side / 2;
        let text = Rect {
            left: cover.right + self.px(12),
            right: buttons[0].left - self.px(6),
            ..visible
        };
        let title = Rect {
            top: middle - self.px(21),
            bottom: middle,
            ..text
        };
        let artist = Rect {
            top: middle,
            bottom: middle + self.px(19),
            ..text
        };
        self.painter
            .label(&media.title, Font::Row, title, self.text, 1.0)?;
        self.painter
            .label(&media.artist, Font::Hint, artist, self.text, 0.65)?;
        self.media_buttons(media, buttons)
    }

    /// Un fader de mezclador, tumbado.
    fn slider(
        &self,
        picture: &Picture,
        name: &str,
        percent: u32,
        muted: bool,
        area: Rect,
    ) -> Result<()> {
        let fade = if muted { 0.5 } else { 1.0 };
        let icon = self.layout.picture(area);
        if self.hovers(icon.inset(-self.px(4))) {
            let around = self.at(icon.inset(-self.px(4)));
            let radius = self.px(6) as f32;
            self.painter.fill(around, radius, self.text, 0.12)?;
        }
        let icon = self.at(icon);
        match picture {
            _ if muted => self.painter.glyph('\u{E74F}', icon, self.text)?,
            Picture::Symbol(symbol) => self.painter.glyph(*symbol, icon, self.text)?,
            Picture::App(app) => self.painter.icon(app, icon, self.text, None)?,
        }
        let rail = self.layout.rail(area);
        let active = self.hover.is_some_and(|hover| {
            hover.contains(rail.left, rail.top) && hover.contains(rail.right, rail.top)
        });
        let rail = self.at(rail);
        let end = self.px(CAP.0 / 2);
        let visible = self.at(area);
        let label = Rect {
            left: rail.left - end,
            top: visible.top + self.px(4),
            right: rail.right + end,
            bottom: visible.top + self.px(25),
        };
        let number = percent.to_string();
        let left = self.right_label(&number, Font::Number, label, self.text, fade)?;
        let label = Rect {
            right: left - self.px(8),
            ..label
        };
        self.painter
            .label(name, Font::Hint, label, self.text, 0.85 * fade)?;

        let radius = self.px(RAIL) as f32 / 2.0;
        let whole = Rect {
            left: rail.left - end,
            right: rail.right + end,
            ..rail
        };
        self.painter.fill(whole, radius, self.text, 0.10)?;
        let x = rail.left + rail.width() * percent.min(100) as i32 / 100;
        let filled = Rect { right: x, ..whole };
        if muted {
            self.painter.fill(filled, radius, self.text, 0.3)?;
        } else if percent > 0 {
            let glow = filled.inset(-self.px(3));
            self.painter
                .fill(glow, radius + self.px(3) as f32, self.tone, 0.14)?;
            let end = if self.end == self.tone {
                self.tone.mix(WHITE, 0.3)
            } else {
                self.end
            };
            self.painter.gradient_along(
                filled,
                radius,
                &[(0.0, self.tone, 1.0), (1.0, end, 1.0)],
            )?;
        }
        self.cap(x, (rail.top + rail.bottom) / 2, muted, active)
    }

    /// El mando del fader: claro, con una línea del color de la sección.
    fn cap(&self, x: i32, y: i32, muted: bool, active: bool) -> Result<()> {
        let grow = if active { self.px(1) } else { 0 };
        let (width, height) = (self.px(CAP.0), self.px(CAP.1));
        let cap = Rect {
            left: x - width / 2,
            top: y - height / 2,
            right: x - width / 2 + width,
            bottom: y - height / 2 + height,
        }
        .inset(-grow);
        let radius = self.px(4) as f32;
        let shadow = Rect {
            top: cap.top + self.px(1),
            bottom: cap.bottom + self.px(2),
            ..cap
        };
        self.painter.fill(shadow, radius, BLACK, 0.3)?;
        let top = Rgb::from_bytes(0xFB, 0xFC, 0xFD);
        let bottom = Rgb::from_bytes(0xD6, 0xDB, 0xE2);
        self.painter
            .gradient(cap, radius, &[(0.0, top, 1.0), (1.0, bottom, 1.0)])?;
        let thickness = self.px(2);
        let line = Rect {
            left: x - thickness / 2,
            right: x - thickness / 2 + thickness,
            ..cap.inset_vertical(self.px(5))
        };
        let (color, opacity) = if muted {
            (BLACK, 0.35)
        } else {
            // El acento de un tema oscuro es demasiado claro sobre el mando.
            (self.tone.mix(BLACK, 0.25), 1.0)
        };
        self.painter.fill(line, 0.0, color, opacity)
    }

    fn choice(
        &self,
        symbol: char,
        name: &str,
        detail: &str,
        active: bool,
        area: Rect,
    ) -> Result<()> {
        let icon = self.at(self.layout.picture(area));
        let visible = self.at(area);
        if self.hovers(area) {
            let wide = Rect {
                left: visible.left - self.px(6),
                right: visible.right + self.px(6),
                ..visible
            };
            self.painter
                .fill(wide, self.px(6) as f32, self.text, 0.10)?;
        }
        let color = if active { self.tone } else { self.text };
        self.painter.glyph(symbol, icon, color)?;
        let label = Rect {
            left: icon.right + self.px(12),
            ..visible
        };
        let left = self.right_label(detail, Font::Hint, label, color, 0.75)?;
        let label = Rect {
            right: left - self.px(8),
            ..label
        };
        self.painter.label(name, Font::Row, label, color, 1.0)
    }

    fn meter(&self, name: &str, detail: &str, percent: u32, area: Rect) -> Result<()> {
        let visible = self.at(area);
        let label = Rect {
            bottom: visible.top + self.px(22),
            ..visible
        };
        let left = self.right_label(detail, Font::Hint, label, self.text, 0.75)?;
        let name_area = Rect {
            right: left - self.px(8),
            ..label
        };
        self.painter
            .label(name, Font::Hint, name_area, self.text, 0.85)?;
        let bar = Rect {
            top: label.bottom + self.px(2),
            bottom: label.bottom + self.px(8),
            ..visible
        };
        if self.style.segments {
            const SEGMENTS: i32 = 36;
            let lit = (percent.min(100) as i32 * SEGMENTS + 50) / 100;
            for index in 0..SEGMENTS {
                let left = bar.left + bar.width() * index / SEGMENTS;
                let next = bar.left + bar.width() * (index + 1) / SEGMENTS;
                let segment = Rect {
                    left,
                    right: next - self.px(2),
                    ..bar
                };
                let opacity = if index < lit { 1.0 } else { 0.18 };
                self.painter.fill(segment, 0.0, self.tone, opacity)?;
            }
            return Ok(());
        }
        let radius = bar.height() as f32 / 2.0;
        self.painter.fill(bar, radius, self.text, 0.10)?;
        let filled = Rect {
            right: bar.left + bar.width() * percent.min(100) as i32 / 100,
            ..bar
        };
        let end = if self.end == self.tone {
            self.tone.mix(WHITE, 0.3)
        } else {
            self.end
        };
        self.painter
            .gradient_along(filled, radius, &[(0.0, self.tone, 1.0), (1.0, end, 1.0)])
    }

    fn month(&self, month: &Month, area: Rect) -> Result<()> {
        let Month {
            title,
            weekdays,
            days,
            month,
            today,
        } = month;
        let header = self.layout.month_header(area);
        let round = self.px(6) as f32;
        for area in header {
            if self.hovers(area) {
                let inside = self.at(area).inset(self.px(3));
                self.painter.fill(inside, round, self.text, 0.10)?;
            }
        }
        let [previous, middle, next] = header.map(|area| self.at(area));
        self.painter.glyph('\u{E76B}', previous, self.text)?;
        self.painter.glyph('\u{E76C}', next, self.text)?;
        self.painter
            .label(title, Font::Strong, middle, self.text, 1.0)?;

        let cell = |column: i32, top: i32, height: i32| Rect {
            left: area.left + area.width() * column / 7,
            top,
            right: area.left + area.width() * (column + 1) / 7,
            bottom: top + height,
        };
        let top = middle.bottom;
        for (column, name) in weekdays.iter().enumerate() {
            let area = cell(column as i32, top, self.px(WEEKDAYS));
            self.painter
                .label(name, Font::Small, area, self.tone, 0.9)?;
        }
        let top = top + self.px(WEEKDAYS);
        for (index, day) in days.iter().enumerate() {
            let index = index as i32;
            let height = self.px(DAY);
            let area = cell(index % 7, top + index / 7 * height, height);
            let number = day.day.to_string();
            if day == today {
                let side = height - self.px(4);
                let left = area.left + (area.width() - side) / 2;
                let circle = Rect {
                    left,
                    top: area.top + self.px(2),
                    right: left + side,
                    bottom: area.top + self.px(2) + side,
                };
                self.painter
                    .fill(circle, side as f32 / 2.0, self.tone, 0.25)?;
                self.painter
                    .label(&number, Font::Strong, area, self.tone, 1.0)?;
            } else {
                let opacity = if day.month == *month { 0.9 } else { 0.35 };
                self.painter
                    .label(&number, Font::Small, area, self.text, opacity)?;
            }
        }
        Ok(())
    }

    fn tray(&self, icons: &[TrayIcon], area: Rect) -> Result<()> {
        let mut tip = "";
        for (index, icon) in icons.iter().enumerate() {
            let cell = self.layout.tray_cell(area, index);
            let visible = self.at(cell);
            if self.hovers(cell) {
                let inside = visible.inset(self.px(3));
                self.painter
                    .fill(inside, self.px(6) as f32, self.text, 0.12)?;
                tip = icon.tip.lines().next().unwrap_or_default();
            }
            let picture = visible.inset((visible.width() - self.px(20)) / 2);
            match &icon.image {
                Some(image) => self.painter.image(image, picture)?,
                None => self.painter.glyph('\u{ECAA}', picture, self.text)?,
            }
        }
        let visible = self.at(area);
        let line = Rect {
            top: visible.bottom - self.px(TRAY_TIP - 4),
            ..visible
        };
        self.painter.label(tip, Font::Hint, line, self.text, 0.75)
    }

    /// La vista previa la pinta Windows encima: aquí va lo que la rodea.
    fn space(
        &self,
        name: &str,
        detail: &str,
        current: bool,
        removable: bool,
        preview: Rect,
        area: Rect,
    ) -> Result<()> {
        let inside = self.at(preview);
        let close = self.layout.preview_close(area);
        let hover = !self.hovers(close)
            && self
                .hover
                .is_some_and(|hover| hover.contains(preview.left, preview.top));
        let edge = inside.inset(-self.px(2));
        let radius = self.px(4) as f32;
        if current {
            self.painter.fill(edge, radius, self.tone, 1.0)?;
        } else {
            let opacity = if hover { 0.55 } else { 0.18 };
            self.painter.fill(edge, radius, self.text, opacity)?;
        }
        self.painter.fill(inside, 0.0, self.back, 1.0)?;

        let cell = self.at(close);
        let mut label = Rect {
            left: area.left,
            right: area.right,
            ..cell
        };
        if removable {
            label.right = cell.left - self.px(4);
            let lit = self.hovers(close);
            if lit {
                let round = self.px(6) as f32;
                let around = cell.inset(self.px(2));
                self.painter.fill(around, round, self.text, 0.12)?;
            }
            self.painter.glyph('\u{E711}', cell, self.text)?;
        }
        let left = self.right_label(detail, Font::Hint, label, self.text, 0.65)?;
        let label = Rect {
            right: left - self.px(8),
            ..label
        };
        let color = if current { self.tone } else { self.text };
        self.painter.label(name, Font::Row, label, color, 1.0)
    }

    /// Texto pegado a la derecha. Devuelve dónde empieza.
    pub fn right_label(
        &self,
        text: &str,
        font: Font,
        area: Rect,
        color: Rgb,
        opacity: f32,
    ) -> Result<i32> {
        if text.is_empty() {
            return Ok(area.right);
        }
        let scale = self.layout.dpi as f32 / 96.0;
        let width = self.gpu.measure(text, font, scale).0.ceil() as i32 + 1;
        let left = area.right - width;
        self.painter
            .label(text, font, Rect { left, ..area }, color, opacity)?;
        Ok(left)
    }
}
