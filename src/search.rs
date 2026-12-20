//! Buscar en el historial de la pestaña (Ctrl+Shift+F).
//!
//! Una barra arriba a la derecha del terminal. Lo que se escribe se busca tal cual o en modo de
//! expresiones regulares (botón .* o Alt+R), sin distinguir mayúsculas salvo que se escriba alguna, como en
//! Alacritty. Todas las coincidencias visibles se resaltan y la actual destaca. Intro o ↑ van a la
//! anterior (más arriba), Shift+Intro o ↓ a la siguiente, y Esc cierra. Si al abrir había un bloque
//! seleccionado, se busca solo en él (la etiqueta "Bloque" lo quita o lo vuelve a poner).
//!
//! Las coincidencias se guardan en coordenadas absolutas (línea + historial), así siguen en su
//! sitio aunque llegue salida nueva. Lo resaltado se calcula en cada fotograma, solo en lo visible.

use crate::config::Theme;
use crate::view::Painter;
use alacritty_terminal::event::EventListener;
use alacritty_terminal::grid::Dimensions;
use alacritty_terminal::index::{Column, Direction, Line, Point};
use alacritty_terminal::term::cell::Flags;
use alacritty_terminal::term::search::{Match, RegexIter, RegexSearch};
use alacritty_terminal::term::{Term, TermMode};
use regex_automata::{meta, util::syntax};
use std::time::{Duration, Instant};

/// Se conservan las coincidencias más recientes, no las más antiguas.
const MAX_MATCHES: usize = 10_000;
/// Como mucho se resaltan estas en pantalla.
const MAX_VISIBLE: usize = 2_000;

/// Pausa antes de repasar el historial, para no hacerlo en cada fotograma.
const REINDEX_AFTER: Duration = Duration::from_millis(100);

/// Coincidencia en coordenadas absolutas: (línea + historial, columna) de inicio y de fin.
type Abs = ((i64, usize), (i64, usize));

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Hit {
    Field,
    Prev,
    Next,
    Close,
    Block,
    Regex,
}

struct Bar<'a> {
    bounds: [f32; 4],
    block: &'static str,
    counter: Option<(&'a str, [f32; 4])>,
}

/// Las coordenadas absolutas siguen sirviendo al crecer el historial, no al
/// redistribuir líneas, vaciar el historial o cambiar de pantalla.
#[derive(Clone, Copy, PartialEq, Eq)]
struct Shape {
    columns: usize,
    lines: usize,
    history: usize,
    alternate: bool,
}

impl Shape {
    fn of<T>(term: &Term<T>) -> Self {
        Self {
            columns: term.columns(),
            lines: term.screen_lines(),
            history: term.history_size(),
            alternate: term.mode().contains(TermMode::ALT_SCREEN),
        }
    }

    fn invalidates(self, old: Self) -> bool {
        self.columns != old.columns
            || self.lines != old.lines
            || self.history < old.history
            || self.alternate != old.alternate
    }
}

/// Cómo se busca. Lo literal, con el buscador de Alacritty, celda a celda. Las expresiones, sobre
/// el texto de cada línea (uniendo las envueltas y sin los blancos del final): el de Alacritty no
/// admite `\b` ni entiende `^` y `$` como principio y fin de línea.
enum Engine {
    Literal(Box<RegexSearch>),
    Regex(meta::Regex),
}

impl Engine {
    fn literal(query: &str) -> Option<Self> {
        Some(Self::Literal(Box::new(
            RegexSearch::new(&escape(query)).ok()?,
        )))
    }

    fn regex(pattern: &str) -> Option<Self> {
        meta::Regex::builder()
            .syntax(syntax::Config::new().case_insensitive(!has_uppercase(pattern)))
            .configure(meta::Config::new().nfa_size_limit(Some(4 << 20)))
            .build(pattern)
            .ok()
            .map(Self::Regex)
    }

    /// Coincidencias entre `from` y `to`, de arriba abajo. Con expresiones, `from` y `to` deben
    /// ser el principio y el final de una línea completa.
    fn iter<'a, T>(
        &'a mut self,
        term: &'a Term<T>,
        from: Point,
        to: Point,
    ) -> Box<dyn Iterator<Item = Match> + 'a> {
        match self {
            Self::Literal(r) => Box::new(RegexIter::new(from, to, Direction::Right, term, r)),
            Self::Regex(r) => Box::new(line_matches(term, r, from.line, to.line)),
        }
    }

    /// Las que se ven, aunque sea en parte, entre las líneas `top` y `bottom`.
    fn visible<T>(&mut self, term: &Term<T>, top: Line, bottom: Line) -> Vec<Match> {
        let start = Point::new(top, Column(0));
        let end = Point::new(bottom, term.last_column());
        // Una línea envuelta puede empezar o acabar fuera de la vista: `^` y `$` la miran entera.
        let (from, to) = match self {
            Self::Literal(_) => (start, end),
            Self::Regex(_) => (term.line_search_left(start), term.line_search_right(end)),
        };
        self.iter(term, from, to)
            .skip_while(|m| *m.end() < start)
            .take_while(|m| *m.start() <= end)
            .take(MAX_VISIBLE)
            .collect()
    }

    /// ¿Sigue `m` en su sitio?
    fn is_at<T>(&mut self, term: &Term<T>, m: &Match) -> bool {
        match self {
            Self::Literal(r) => {
                term.regex_search_right(r, *m.start(), *m.end()).as_ref() == Some(m)
            }
            Self::Regex(_) => {
                let (from, to) = (
                    term.line_search_left(*m.start()),
                    term.line_search_right(*m.end()),
                );
                self.iter(term, from, to).any(|found| found == *m)
            }
        }
    }
}

/// Coincidencias de `regex` en cada línea completa entre `top` y `bottom`.
fn line_matches<'a, T>(
    term: &'a Term<T>,
    regex: &'a meta::Regex,
    top: Line,
    bottom: Line,
) -> impl Iterator<Item = Match> + 'a {
    let mut line = top;
    let mut text = String::new();
    // Celda de cada carácter: (byte donde empieza, primera celda, última celda).
    let mut cells: Vec<(usize, Point, Point)> = Vec::new();
    std::iter::from_fn(move || {
        if line > bottom {
            return None;
        }
        text.clear();
        cells.clear();
        loop {
            let row = &term.grid()[line];
            for i in 0..term.columns() {
                let cell = &row[Column(i)];
                if cell
                    .flags
                    .intersects(Flags::WIDE_CHAR_SPACER | Flags::LEADING_WIDE_CHAR_SPACER)
                {
                    continue;
                }
                let wide = cell.flags.contains(Flags::WIDE_CHAR) && i + 1 < term.columns();
                let end = Column(i + usize::from(wide));
                cells.push((
                    text.len(),
                    Point::new(line, Column(i)),
                    Point::new(line, end),
                ));
                text.push(if cell.c == '\0' { ' ' } else { cell.c });
            }
            let wrapped = row[term.last_column()].flags.contains(Flags::WRAPLINE);
            line += 1;
            if !wrapped || line > bottom {
                break;
            }
        }
        let text = text.trim_end_matches(' ');
        let found: Vec<Match> = regex
            .find_iter(text)
            .filter(|m| !m.is_empty())
            .map(|m| {
                let first = cells.partition_point(|c| c.0 < m.start());
                let last = cells.partition_point(|c| c.0 < m.end()) - 1;
                cells[first].1..=cells[last].2
            })
            .collect();
        Some(found)
    })
    .flatten()
}

/// ¿Busca `pattern` alguna mayúscula? Las de los escapes (`\S`, `\W`, `\p{Lu}`…) y las de
/// `(?P<nombre>` no son letras que buscar.
fn has_uppercase(pattern: &str) -> bool {
    let mut chars = pattern.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '\\' => {
                let kind = chars.next();
                if matches!(kind, Some('p' | 'P' | 'x' | 'u' | 'U' | 'b')) {
                    if chars.peek() == Some(&'{') {
                        chars.by_ref().find(|c| *c == '}');
                    } else if matches!(kind, Some('p' | 'P')) {
                        chars.next();
                    }
                }
            }
            '(' if chars.peek() == Some(&'?') => {
                chars.by_ref().find(|c| matches!(c, '>' | ':' | ')'));
            }
            c if c.is_uppercase() => return true,
            _ => {}
        }
    }
    false
}

pub struct Search {
    pub tab: u64,
    pub query: String,
    regex_mode: bool,
    engine: Option<Engine>,
    matches: Vec<Abs>,
    truncated: bool,
    shape: Option<Shape>,
    reindex_at: Option<Instant>,
    /// Las coordenadas ya no valen (cambió el tamaño, se perdió el bloque…): hasta el repaso no
    /// se sabe cuál es la actual.
    moved: bool,
    /// Justo tras un repaso la actual ya no coincidía con lo que se ve: otro no lo arreglaría.
    discrepancy: bool,
    index: Option<usize>,
    /// Bloque seleccionado al abrir; `block_only` limita la búsqueda a él.
    block: Option<u32>,
    block_only: bool,
    /// Líneas absolutas del bloque (mientras se busca solo en él).
    range: Option<(i64, i64)>,
    /// Zonas pulsables de la barra (se calculan al dibujarla).
    pub hits: Vec<(Hit, [f32; 4])>,
    bounds: Option<[f32; 4]>,
}

/// Lo que se resalta en el fotograma actual.
#[derive(Default)]
pub struct Highlights {
    pub all: Vec<Match>,
    pub current: Option<Match>,
}

/// El texto se busca literal: se escapan los caracteres especiales de las expresiones regulares.
fn escape(q: &str) -> String {
    let mut out = String::with_capacity(q.len() + 8);
    for c in q.chars() {
        if "\\.+*?()|[]{}^$#&-~".contains(c) {
            out.push('\\');
        }
        out.push(c);
    }
    out
}

fn abs<T>(term: &Term<T>, p: Point) -> (i64, usize) {
    (p.line.0 as i64 + term.history_size() as i64, p.column.0)
}

fn point<T>(term: &Term<T>, a: (i64, usize)) -> Point {
    Point::new(Line((a.0 - term.history_size() as i64) as i32), Column(a.1))
}

impl Search {
    pub fn new(tab: u64, block: Option<u32>) -> Self {
        Self {
            tab,
            query: String::new(),
            regex_mode: false,
            engine: None,
            matches: Vec::new(),
            truncated: false,
            shape: None,
            reindex_at: None,
            moved: false,
            discrepancy: false,
            index: None,
            block,
            block_only: block.is_some(),
            range: None,
            hits: Vec::new(),
            bounds: None,
        }
    }

    /// Conserva la consulta y el ámbito al cambiar de modo.
    pub fn toggle_regex<T: EventListener>(&mut self, term: &mut Term<T>) {
        self.regex_mode = !self.regex_mode;
        self.update(term);
    }

    /// Solo hay un ámbito alternativo si se abrió con un bloque seleccionado.
    pub fn toggle_block<T: EventListener>(&mut self, term: &mut Term<T>) {
        if self.block.is_some() {
            self.block_only = !self.block_only;
            self.update(term);
        }
    }

    /// Cambió lo buscado o el ámbito: busca de nuevo y va a la coincidencia más cercana por encima
    /// del final de lo que se ve (la más reciente, si no se ha desplazado).
    pub fn update<T: EventListener>(&mut self, term: &mut Term<T>) {
        self.discrepancy = false;
        self.engine = if self.query.is_empty() {
            None
        } else if self.regex_mode {
            Engine::regex(&self.query)
        } else {
            Engine::literal(&self.query)
        };
        self.refresh(term);
        self.index = self.nearest(term);
        self.reveal(term);
    }

    fn nearest<T>(&self, term: &Term<T>) -> Option<usize> {
        let bottom = term.screen_lines() as i64 - 1 - term.grid().display_offset() as i64
            + term.history_size() as i64;
        self.matches
            .iter()
            .rposition(|m| m.0 .0 <= bottom)
            .or((!self.matches.is_empty()).then_some(0))
    }

    pub fn deadline(&self) -> Option<Instant> {
        self.reindex_at
    }

    /// Un único repaso al dejar de arrastrar. La expresión se reutiliza y no se
    /// desplaza la vista que el usuario acaba de ajustar.
    pub fn reindex<T>(&mut self, term: &Term<T>) {
        let old_index = self.index;
        let old_len = self.matches.len();
        self.refresh(term);
        self.index = if old_len == self.matches.len() {
            old_index
        } else {
            self.nearest(term)
        };
        // Con el terminal aún bloqueado: si ya no cuadra, no es por salida nueva y repetirlo no
        // sirve. Si cuadra, el próximo desacuerdo será salida nueva y merece otro repaso.
        self.discrepancy = self.window(term).is_some_and(|w| self.compare(term, w).2);
    }

    /// Recalcula todas las coincidencias (en todo el historial o en el bloque).
    fn refresh<T>(&mut self, term: &Term<T>) {
        self.matches.clear();
        self.truncated = false;
        self.shape = Some(Shape::of(term));
        self.reindex_at = None;
        self.moved = false;
        self.range = None;
        let Some(engine) = self.engine.as_mut() else {
            return;
        };
        let last_col = Column(term.columns() - 1);
        let mut start = Point::new(term.topmost_line(), Column(0));
        let mut end = Point::new(term.bottommost_line(), last_col);
        if self.block_only {
            let Some(r) = self
                .block
                .and_then(|id| crate::blocks::find_block(term, id))
            else {
                // Si el bloque salió del historial, no buscar fuera de él.
                return;
            };
            start = Point::new(r.start, Column(0));
            end = Point::new(r.end, last_col);
            self.range = Some((abs(term, start).0, abs(term, end).0));
        }
        // Por tramos desde abajo. Dentro de cada tramo se busca de izquierda a
        // derecha para que «aa» en «aaa» coincida en las mismas celdas que al pintar.
        // No cortar líneas envueltas ni salirse del bloque elegido.
        loop {
            let from = Point::new((end.line - 127_i32).max(start.line), Column(0));
            let from = term.line_search_left(from).max(start);
            let base = self.matches.len();
            let remaining = MAX_MATCHES - base;
            let mut first = 0;
            for m in engine.iter(term, from, end) {
                if remaining == 0 {
                    self.truncated = true;
                    break;
                }
                let item = (abs(term, *m.start()), abs(term, *m.end()));
                if self.matches.len() < MAX_MATCHES {
                    self.matches.push(item);
                } else {
                    // Ventana circular en el último tramo: tampoco se reserva
                    // memoria extra si una sola línea contiene miles de resultados.
                    self.truncated = true;
                    self.matches[base + first] = item;
                    first = (first + 1) % remaining;
                }
            }
            self.matches[base..].rotate_left(first);
            self.matches[base..].reverse();
            if self.truncated || from == start {
                break;
            }
            end = Point::new(from.line - 1_i32, last_col);
        }
        self.matches.reverse();
    }

    /// Va a la coincidencia anterior (`up`, más arriba) o a la siguiente, dando la vuelta.
    pub fn step<T: EventListener>(&mut self, term: &mut Term<T>, up: bool) {
        let cur = self.current();
        let reflow = self.moved
            || self
                .shape
                .is_some_and(|old| Shape::of(term).invalidates(old));
        self.reindex(term); // pudo llegar salida nueva
        let n = self.matches.len();
        if n == 0 {
            self.index = None;
            return;
        }
        let i = if reflow {
            self.index
        } else {
            // Con el historial lleno, la salida nueva mueve las coordenadas: vale el índice.
            cur.and_then(|c| self.matches.iter().position(|m| *m == c))
                .or(self.index)
        };
        self.index = Some(match (i, up) {
            (Some(i), true) => (i + n - 1) % n,
            (Some(i), false) => (i + 1) % n,
            (None, _) => n - 1,
        });
        self.reveal(term);
    }

    fn current(&self) -> Option<Abs> {
        self.index.and_then(|i| self.matches.get(i).copied())
    }

    /// Desplaza la vista para que se vea la coincidencia actual.
    fn reveal<T: EventListener>(&self, term: &mut Term<T>) {
        if let Some((a, _)) = self.current() {
            term.scroll_to_point(point(term, a));
        }
    }

    /// "3/17", "Sin resultados"…
    pub fn counter(&self) -> String {
        let n = self.matches.len();
        let more = if self.truncated { "+" } else { "" };
        match self.index {
            _ if self.query.is_empty() => String::new(),
            _ if self.engine.is_none() => "Patrón no válido".into(),
            _ if self.moved => "…".into(),
            _ if n == 0 => "Sin resultados".into(),
            Some(i) => format!("{}/{n}{more}", i + 1),
            None => format!("{n}{more}"),
        }
    }

    /// Con el historial lleno, cada línea nueva borra la más antigua y todo sube una. El ancla del
    /// bloque dice cuánto: se busca hacia arriba y se corrigen las coordenadas, sin repasar el
    /// historial en cada fotograma. `false` = el bloque ya no está.
    fn follow_block<T>(&mut self, term: &Term<T>) -> bool {
        let Some((start, end)) = self.range else {
            return false;
        };
        let hs = term.history_size() as i64;
        let from = start.min(term.bottommost_line().0 as i64 + hs);
        let Some(now) = (0..=from)
            .rev()
            .find(|a| crate::blocks::line_anchor(term, Line((a - hs) as i32)) == self.block)
        else {
            return false;
        };
        let shift = start - now;
        if shift > 0 {
            self.range = Some((now, end - shift));
            for (a, b) in &mut self.matches {
                a.0 -= shift;
                b.0 -= shift;
            }
        }
        true
    }

    /// Líneas a la vista en las que se busca.
    fn window<T>(&self, term: &Term<T>) -> Option<(Line, Line)> {
        let off = term.grid().display_offset() as i32;
        let hs = term.history_size() as i64;
        let mut top = Line(-off);
        let mut bottom = Line(term.screen_lines() as i32 - 1 - off);
        if self.block_only {
            let (a, b) = self.range?;
            top = top.max(Line((a - hs) as i32));
            bottom = bottom.min(Line((b - hs) as i32));
        }
        (top <= bottom).then_some((top, bottom))
    }

    /// Lo que coincide entre esas líneas, la actual si está entre ello y si hay desacuerdo: la
    /// actual debería verse y no está, o aparece el primer resultado.
    fn compare<T>(
        &mut self,
        term: &Term<T>,
        (top, bottom): (Line, Line),
    ) -> (Vec<Match>, Option<Match>, bool) {
        let current = self.current();
        let Some(engine) = self.engine.as_mut() else {
            return Default::default();
        };
        let all = engine.visible(term, top, bottom);
        let Some((a, b)) = current else {
            let mismatch = !all.is_empty();
            return (all, None, mismatch);
        };
        let found = point(term, a)..=point(term, b);
        let inside = found.start().line >= top && found.end().line <= bottom;
        // El límite de resaltados no debe ocultar la coincidencia elegida.
        let full = all.len() == MAX_VISIBLE;
        let dense = full
            && inside
            && all.last().is_some_and(|last| found.start() > last.end())
            && engine.is_at(term, &found);
        if dense || all.contains(&found) {
            (all, Some(found), false)
        } else {
            (all, None, inside && !full)
        }
    }

    /// Coincidencias de lo que se ve, para resaltarlas, y la actual.
    pub fn highlights<T>(&mut self, term: &Term<T>) -> Highlights {
        let mut h = Highlights::default();
        if self.engine.is_none() {
            return h;
        }
        let shape = Shape::of(term);
        if self
            .shape
            .replace(shape)
            .is_some_and(|old| shape.invalidates(old))
        {
            self.moved = true;
            self.reindex_at = Some(Instant::now() + REINDEX_AFTER);
        }
        if self.block_only {
            if self.range.is_none() || self.moved {
                return h;
            }
            if !self.follow_block(term) {
                self.moved = true;
                self.reindex_at = Some(Instant::now() + REINDEX_AFTER);
                return h;
            }
        }
        let Some(window) = self.window(term) else {
            return h;
        };
        let (all, current, mismatch) = self.compare(term, window);
        h.all = all;
        if !self.moved {
            h.current = current;
            // Con el historial lleno, la salida nueva mueve las líneas sin avisar.
            if !mismatch {
                self.discrepancy = false;
            } else if !self.discrepancy && self.reindex_at.is_none() {
                self.reindex_at = Some(Instant::now() + REINDEX_AFTER);
            }
        }
        h
    }

    /// Ante la falta de ancho, separar la consulta de los controles y solo después
    /// abreviar etiquetas. Las mismas cajas se usan para dibujar y recibir clics.
    fn arrange<'a>(
        &mut self,
        [x, y, area_w, area_h]: [f32; 4],
        s: f32,
        line: f32,
        counter: &'a str,
        mut measure: impl FnMut(&str) -> f32,
    ) -> Option<Bar<'a>> {
        self.hits.clear();
        self.bounds = None;
        let w = (460.0 * s).min(area_w - 16.0 * s).floor();
        if w < 24.0 * s || area_h < line {
            return None;
        }
        let h = (line + 16.0 * s).round().min(area_h);
        let bx = (x + area_w - w - 12.0 * s).round();
        let by = y + (8.0 * s).min(area_h - h).floor();
        let btn = (28.0 * s).round();
        let pad = 6.0 * s;
        let edge = bx + w - pad;
        let mut top = edge;
        if w >= 80.0 * s {
            top -= btn;
            self.hits.push((Hit::Close, [top, by, btn, h]));
        }
        let regex_w = measure(".*") + 16.0 * s;
        let block_w = if self.block.is_some() {
            measure("Bloque") + 24.0 * s
        } else {
            0.0
        };
        let nav_w = btn * 2.0 + pad;
        // Reservar el mensaje más ancho evita saltos al ir escribiendo.
        let longest = measure("Patrón no válido")
            .max(measure("Sin resultados"))
            .max(measure("10000/10000+"));
        let full = 104.0 * s + regex_w + 8.0 * s + block_w + nav_w + longest + 10.0 * s;
        let split = top - bx < full && by + 2.0 * h <= y + area_h;
        let row = if split { by + h } else { by };
        let mut right = if split { edge } else { top };
        let left = bx
            + if split {
                pad
            } else {
                (104.0 * s).min((top - bx).max(0.0) * 0.56)
            };
        let short = match counter {
            "Patrón no válido" => "Error",
            "Sin resultados" => "0",
            _ => counter,
        };
        let tiny = if short == "Error" { "!" } else { short };
        let mut bar = Bar {
            bounds: [bx, by, w, h],
            block: "",
            counter: None,
        };
        // No recortar un contador ("1/10…" sería ambiguo). En el mínimo quedan
        // la consulta y los atajos de teclado, aunque ya no quepan los botones.
        for (block, text, arrows, regex) in [
            ("Bloque", counter, true, true),
            ("Bloque", short, true, true),
            ("B", short, true, true),
            ("Bloque", counter, false, true),
            ("Bloque", short, false, true),
            ("B", short, false, true),
            ("B", tiny, false, true),
            ("", tiny, false, true),
            ("", tiny, false, false),
        ] {
            let block = if self.block.is_some() { block } else { "" };
            let bw = if block.is_empty() {
                0.0
            } else {
                measure(block) + 24.0 * s
            };
            let rw = if regex { regex_w + 8.0 * s } else { 0.0 };
            let cw = if text.is_empty() {
                0.0
            } else {
                measure(text) + 10.0 * s
            };
            let nw = if arrows { nav_w } else { 0.0 };
            if bw + rw + cw + nw > right - left {
                continue;
            }
            if split && bw + rw + cw + nw > 0.0 {
                bar.bounds[3] = 2.0 * h;
            }
            if arrows {
                for hit in [Hit::Next, Hit::Prev] {
                    right -= btn;
                    self.hits.push((hit, [right, row, btn, h]));
                }
                right -= pad;
            }
            for (hit, width) in [(Hit::Regex, rw), (Hit::Block, bw)] {
                if width > 0.0 {
                    right -= width;
                    self.hits
                        .push((hit, [right + 8.0 * s, row, width - 8.0 * s, h]));
                }
            }
            bar.block = block;
            if !text.is_empty() {
                right -= cw;
                bar.counter = Some((text, [right, row, cw, h]));
            }
            break;
        }
        let field = if split { top } else { right };
        self.hits.push((Hit::Field, [bx, by, field - bx, h]));
        self.bounds = Some(bar.bounds);
        Some(bar)
    }

    /// Barra de búsqueda en la esquina superior derecha del panel.
    pub fn draw(
        &mut self,
        p: &mut Painter,
        theme: &Theme,
        x: f32,
        y: f32,
        [area_w, area_h]: [f32; 2],
        s: f32,
    ) {
        let line = p.ui_metrics().height;
        let counter = self.counter();
        let Some(bar) = self.arrange([x, y, area_w, area_h], s, line, &counter, |t| {
            p.ui_measure(t)
        }) else {
            return;
        };
        let [bx, by, w, bh] = bar.bounds;
        let radius = if theme.style.interface == crate::style::Interface::Floating {
            (12.0 * s).round()
        } else {
            (9.0 * s).round()
        };
        p.card(
            bx,
            by,
            w,
            bh,
            crate::ui::surface(theme, 0.06),
            theme.foreground,
            radius,
            s,
        );
        let dimc = crate::ui::dim(theme);
        if let Some((text, [x, y, w, h])) = bar.counter {
            let color = if self.matches.is_empty() {
                theme.palette[1]
            } else {
                dimc
            };
            p.ui_text_in(x, y, h, text, color, w);
        }
        for &(hit, [x, y, w, h]) in &self.hits {
            let (cx, cy) = (x + w / 2.0, y + h / 2.0);
            let (k, t) = (4.0 * s, 1.5 * s);
            match hit {
                Hit::Close => crate::ui::cross(p, cx, cy, k * 0.85, t, theme.foreground),
                Hit::Next | Hit::Prev => {
                    let d = if hit == Hit::Prev { k * 0.5 } else { -k * 0.5 };
                    p.line(cx - k, cy + d, cx, cy - d, t, theme.foreground, 1.0);
                    p.line(cx, cy - d, cx + k, cy + d, t, theme.foreground, 1.0);
                }
                Hit::Regex | Hit::Block => {
                    let (label, active) = if hit == Hit::Regex {
                        (".*", self.regex_mode)
                    } else {
                        (bar.block, self.block_only)
                    };
                    let (fill, alpha, color) = if active {
                        (theme.accent, 0.25, theme.foreground)
                    } else {
                        (theme.foreground, 0.06, dimc)
                    };
                    let ph = (h - 12.0 * s).max(line);
                    p.rounded(x, cy - ph / 2.0, w, ph, fill, alpha, (ph / 2.0).round());
                    p.ui_text_in(x + 8.0 * s, y, h, label, color, w - 6.0 * s);
                }
                Hit::Field => {
                    let fx = if w >= 88.0 * s {
                        crate::ui::magnifier(p, x + 18.0 * s, cy, s, dimc);
                        x + 32.0 * s
                    } else {
                        x + 6.0 * s
                    };
                    let room = (x + w - fx - 6.0 * s).max(0.0);
                    let drawn = if self.query.is_empty() {
                        let hint = if self.regex_mode {
                            "Expresión regular"
                        } else {
                            "Buscar"
                        };
                        if p.ui_measure(hint) <= room {
                            p.ui_text_in(fx, y, h, hint, dimc, room);
                        }
                        0.0
                    } else {
                        // La entrada se edita por el final: conservarlo visible junto al cursor.
                        let length = p.ui_measure(&self.query);
                        let offset = (length - room).max(0.0);
                        p.ui_text_clipped(
                            fx - offset,
                            y,
                            h,
                            &self.query,
                            theme.foreground,
                            (fx, fx + room),
                            (offset > 0.0, false),
                        );
                        length.min(room)
                    };
                    p.rect(
                        fx + drawn + 1.0,
                        (cy - line / 2.0).round(),
                        (1.5 * s).max(1.0),
                        line.round(),
                        theme.cursor,
                        1.0,
                    );
                }
            }
        }
    }

    pub fn hit(&self, x: f32, y: f32) -> Option<Hit> {
        self.hits
            .iter()
            .find(|(_, [hx, hy, hw, hh])| x >= *hx && x < hx + hw && y >= *hy && y < hy + hh)
            .map(|(h, _)| *h)
            .or_else(|| {
                let [a, b, w, h] = self.bounds?;
                // El contador y los huecos no deben enviar el clic al terminal.
                (x >= a && x < a + w && y >= b && y < b + h).then_some(Hit::Field)
            })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use alacritty_terminal::event::VoidListener;
    use alacritty_terminal::term::test::TermSize;
    use alacritty_terminal::term::Config;
    use alacritty_terminal::vte::ansi::Processor;

    fn term(text: &str) -> Term<VoidListener> {
        let mut t = Term::new(Config::default(), &TermSize::new(30, 5), VoidListener);
        let mut p: Processor = Processor::new();
        p.advance(&mut t, text.replace('\n', "\r\n").as_bytes());
        t
    }

    #[test]
    fn busca_literal_y_recorre() {
        // 8 líneas en 5 de pantalla: hay historial.
        let mut t = term("error: uno\nok\nError: dos\nok\nlinea (a+b)\nerror: tres\nok\nfin");
        let mut s = Search::new(1, None);
        s.query = "error".into();
        s.update(&mut t);
        assert_eq!(
            s.counter(),
            "3/3",
            "sin mayúsculas no distingue; empieza por la última"
        );
        s.step(&mut t, true);
        assert_eq!(s.counter(), "2/3");
        s.step(&mut t, true);
        s.step(&mut t, true);
        assert_eq!(s.counter(), "3/3", "da la vuelta");
        s.query = "Error".into();
        s.update(&mut t);
        assert_eq!(s.counter(), "1/1", "con mayúscula, sí distingue");
        // Al ir a la primera coincidencia (en el historial), la vista sube.
        assert!(t.grid().display_offset() > 0);
        s.query = "(a+b)".into();
        s.update(&mut t);
        assert_eq!(
            s.counter(),
            "1/1",
            "se busca literal, no como expresión regular"
        );
        s.query = "nada".into();
        s.update(&mut t);
        assert_eq!(s.counter(), "Sin resultados");
        s.query.clear();
        s.update(&mut t);
        assert_eq!(s.counter(), "");
    }

    #[test]
    fn alterna_expresiones_sin_cambiar_la_consulta() {
        let mut t = term("error 42\nok\nERROR 7");
        let mut s = Search::new(1, None);
        s.query = r"error [0-9]+".into();
        s.update(&mut t);
        assert_eq!(s.counter(), "Sin resultados");
        s.toggle_regex(&mut t);
        assert_eq!(s.counter(), "2/2");
        assert_eq!(s.highlights(&t).all.len(), 2);
        s.step(&mut t, true);
        assert_eq!(s.counter(), "1/2");
        s.toggle_regex(&mut t);
        assert_eq!(s.counter(), "Sin resultados");
        assert_eq!(s.query, "error [0-9]+");
    }

    #[test]
    fn patron_incompleto_no_conserva_resultados_anteriores() {
        let mut t = term("dato [");
        let mut s = Search::new(1, None);
        s.query = "[".into();
        s.update(&mut t);
        assert_eq!(s.counter(), "1/1");
        s.toggle_regex(&mut t);
        s.step(&mut t, false);
        assert_eq!(s.counter(), "Patrón no válido");
        assert!(s.highlights(&t).all.is_empty());
        assert!(s.highlights(&t).current.is_none());
        s.query = "[a]".into();
        s.update(&mut t);
        assert_eq!(s.counter(), "1/1");
        s.query.clear();
        s.update(&mut t);
        assert_eq!(s.counter(), "");
    }

    #[test]
    fn bloque_perdido_no_amplia_el_ambito() {
        let mut t = term("error");
        let mut s = Search::new(1, Some(99));
        s.query = "error".into();
        s.update(&mut t);
        assert_eq!(s.counter(), "Sin resultados");
        assert!(s.highlights(&t).all.is_empty());
        s.toggle_regex(&mut t);
        assert_eq!(s.counter(), "Sin resultados");
        s.toggle_block(&mut t);
        assert_eq!(s.counter(), "1/1");
    }

    #[test]
    fn ambito_sin_bloque_no_cambia_la_busqueda() {
        let mut t = term("uno dos uno");
        let mut search = Search::new(1, None);
        search.query = "uno".into();
        search.update(&mut t);
        search.step(&mut t, true);
        search.toggle_block(&mut t);
        assert_eq!(search.counter(), "1/2");
        assert!(!search.block_only);
    }

    #[test]
    fn barra_adaptable_y_zonas_sin_solapar() {
        let mut search = Search::new(1, Some(1));
        for s in [1.0, 1.25, 2.0] {
            for width in [720.0, 390.0, 285.0, 200.0, 145.0, 90.0, 48.0] {
                for height in [300.0, 42.0, 19.0] {
                    let area = [51.0, 92.0, width * s, height * s];
                    let label = "Patrón no válido";
                    let bar = search
                        .arrange(area, s, 16.0 * s, label, |t| {
                            t.chars().count() as f32 * 8.0 * s
                        })
                        .unwrap();
                    let [x, y, w, h] = bar.bounds;
                    assert!(x >= area[0] && y >= area[1]);
                    assert!(x + w <= area[0] + area[2] && y + h <= area[1] + area[3]);
                    let mut boxes = Vec::new();
                    if let Some((text, rect)) = bar.counter {
                        assert!(matches!(text, "Patrón no válido" | "Error" | "!"));
                        let [a, b, u, v] = rect;
                        assert_eq!(search.hit(a + u / 2.0, b + v / 2.0), Some(Hit::Field));
                        boxes.push(rect);
                    }
                    assert_eq!(search.hit(x - 1.0, y), None);
                    for &(hit, rect) in &search.hits {
                        let [a, b, u, v] = rect;
                        assert!(u > 0.0 && v > 0.0);
                        assert_eq!(search.hit(a + u / 2.0, b + v / 2.0), Some(hit));
                        boxes.push(rect);
                    }
                    for (i, &[a, b, u, v]) in boxes.iter().enumerate() {
                        assert!(a >= x && b >= y && a + u <= x + w && b + v <= y + h);
                        for &[c, d, r, t] in &boxes[..i] {
                            assert!(a + u <= c || c + r <= a || b + v <= d || d + t <= b);
                        }
                    }
                    assert!(search.hits.iter().any(|(hit, _)| *hit == Hit::Field));
                    if width >= 285.0 && height >= 300.0 {
                        assert_eq!(search.hits.len(), 6);
                        assert!(bar.counter.is_some());
                    }
                }
            }
        }
        assert!(search
            .arrange([0.0, 0.0, 12.0, 24.0], 1.0, 16.0, "", |_| 2.0)
            .is_none());
        assert!(search.hits.is_empty());
        assert_eq!(search.hit(55.0, 94.0), None);
    }

    #[test]
    fn reflujo_conserva_la_coincidencia_y_agrupa_redibujados() {
        let mut t = term("café desde 東京 al final\ncafé");
        let mut s = Search::new(1, None);
        s.query = "café".into();
        s.update(&mut t);
        s.step(&mut t, true);
        assert_eq!(s.counter(), "1/2");
        t.resize(TermSize::new(12, 6));
        assert!(s.highlights(&t).current.is_none());
        let at = s.deadline().unwrap();
        s.highlights(&t);
        assert_eq!(s.deadline(), Some(at));
        let offset = t.grid().display_offset();
        s.reindex(&t);
        assert_eq!(s.counter(), "1/2");
        assert_eq!(t.grid().display_offset(), offset);
        assert_eq!(s.deadline(), None);
        let (a, b) = s.current().unwrap();
        assert_eq!(t.bounds_to_string(point(&t, a), point(&t, b)), "café");
        // Conservar el desplazamiento puede dejar el resultado fuera de la vista.
        s.reveal(&mut t);
        assert_eq!(s.highlights(&t).current, Some(point(&t, a)..=point(&t, b)));
        assert_eq!(s.deadline(), None);
        t.resize(TermSize::new(15, 6));
        s.step(&mut t, false);
        assert_eq!(s.counter(), "2/2");
        assert_eq!(s.deadline(), None);
    }

    #[test]
    fn borrar_historial_no_resalta_otro_texto() {
        let mut t = term("error\nuno\ndos\ntres\nactual\nfinal");
        let mut s = Search::new(1, None);
        s.query = "error".into();
        s.update(&mut t);
        assert_eq!(s.counter(), "1/1");
        t.grid_mut().clear_history();
        assert!(s.highlights(&t).current.is_none());
        assert!(s.deadline().is_some());
        s.reindex(&t);
        assert_eq!(s.counter(), "Sin resultados");
        let mut p: Processor = Processor::new();
        p.advance(&mut t, b" error");
        assert_eq!(s.highlights(&t).all.len(), 1);
        assert!(s.deadline().is_some());
        s.reindex(&t);
        assert_eq!(s.counter(), "1/1");
        p.advance(&mut t, b"\r\x1b[2Kfin");
        assert!(s.highlights(&t).current.is_none());
        assert!(s.deadline().is_some());
    }

    #[test]
    fn limite_de_resultados_prioriza_los_mas_recientes() {
        let mut t = term(&("x".repeat(20) + "\n").repeat(MAX_MATCHES / 20));
        let mut s = Search::new(1, None);
        s.query = "x".into();
        s.update(&mut t);
        assert_eq!(s.counter(), "10000/10000");
        let mut p: Processor = Processor::new();
        p.advance(&mut t, b"x");
        s.update(&mut t);
        assert_eq!(s.counter(), "10000/10000+");
        assert_eq!(s.matches.len(), MAX_MATCHES);
        assert_eq!(s.matches[0].0, (0, 1));
        assert_eq!(s.current().unwrap().0, (500, 0));
        assert!(s.matches.windows(2).all(|m| m[0] < m[1]));
        s.step(&mut t, false);
        assert_eq!(s.counter(), "1/10000+");
    }

    #[test]
    fn el_limite_de_resaltado_conserva_la_actual() {
        let mut t = Term::new(Config::default(), &TermSize::new(80, 30), VoidListener);
        let mut p: Processor = Processor::new();
        p.advance(&mut t, &vec![b'a'; MAX_VISIBLE + 3]);
        let mut s = Search::new(1, None);
        s.query = "a".into();
        s.update(&mut t);
        let h = s.highlights(&t);
        assert_eq!(h.all.len(), MAX_VISIBLE);
        let current = h.current.expect("también se ve la última");
        assert_eq!(current.start(), &Point::new(Line(25), Column(2)));
        assert_eq!(s.deadline(), None);
    }

    #[test]
    fn resalta_lo_visible() {
        let mut t = term("aa bb aa\nbb aa");
        let mut s = Search::new(1, None);
        s.query = "aa".into();
        s.update(&mut t);
        let h = s.highlights(&t);
        assert_eq!(h.all.len(), 3);
        assert_eq!(
            h.current.as_ref().map(|m| *m.start()),
            Some(Point::new(Line(1), Column(3))),
            "la última"
        );
    }

    /// Terminal con el historial ya lleno: cada línea nueva borra la más antigua.
    fn full() -> Term<VoidListener> {
        let config = Config {
            scrolling_history: 20,
            ..Config::default()
        };
        let mut t = Term::new(config, &TermSize::new(30, 5), VoidListener);
        feed(&mut t, &"x\n".repeat(40));
        assert_eq!(t.history_size(), 20);
        t
    }

    fn feed(t: &mut Term<VoidListener>, text: &str) {
        let mut p: Processor = Processor::new();
        p.advance(t, text.replace('\n', "\r\n").as_bytes());
    }

    fn regex(t: &mut Term<VoidListener>, pattern: &str) -> Search {
        let mut s = Search::new(1, None);
        s.query = pattern.into();
        s.toggle_regex(t);
        s
    }

    fn texts(t: &Term<VoidListener>, s: &Search) -> Vec<String> {
        s.matches
            .iter()
            .map(|(a, b)| t.bounds_to_string(point(t, *a), point(t, *b)))
            .collect()
    }

    #[test]
    fn expresiones_con_principio_fin_y_palabra() {
        let mut t = term("ERROR42 done\nfoo failed\nfood foo");
        for (pattern, found) in [
            ("^foo", &["foo", "foo"][..]),
            ("failed$", &["failed"]),
            (r"\bfoo\b", &["foo", "foo"]),
            (r"^\w+$", &[]),
            // Los blancos que completan la línea no son texto.
            ("foo.*", &["foo failed", "food foo"]),
            ("^$", &[]),
        ] {
            let mut s = regex(&mut t, pattern);
            assert_eq!(texts(&t, &s), found, "{pattern}");
            let h = s.highlights(&t);
            assert_eq!(h.all.len(), found.len(), "{pattern}");
            assert_eq!(h.current.is_some(), !found.is_empty(), "{pattern}");
            assert_eq!(s.deadline(), None, "{pattern}");
        }
    }

    #[test]
    fn las_mayusculas_de_los_escapes_no_cuentan() {
        for p in [
            r"error\S+",
            r"error\W?\d",
            r"error\D*",
            r"error\P{Lu}",
            r"error\PL",
            r"(?P<Num>error)",
        ] {
            assert!(!has_uppercase(p), "{p}");
        }
        for p in ["Error", r"\SError", r"\\S", r"\p{Lu}A", r"(?:E)"] {
            assert!(has_uppercase(p), "{p}");
        }
        let mut t = term("ERROR42");
        assert_eq!(regex(&mut t, r"error\S+").counter(), "1/1");
        assert_eq!(regex(&mut t, r"Error\S+").counter(), "Sin resultados");
    }

    #[test]
    fn expresiones_en_lineas_envueltas_y_caracteres_anchos() {
        // 30 columnas: la primera línea ocupa dos filas y la palabra queda partida.
        let mut t = term(&format!("{}final\n東京 café fin", "a".repeat(28)));
        let mut s = regex(&mut t, "^a+final$");
        assert_eq!(texts(&t, &s), ["a".repeat(28) + "final"]);
        assert_eq!(
            s.highlights(&t).current,
            Some(Point::new(Line(0), Column(0))..=Point::new(Line(1), Column(2)))
        );
        // Con su principio fuera de la vista sigue siendo la misma línea.
        feed(&mut t, "\n1\n2\n3");
        assert_eq!(t.history_size(), 1);
        let h = s.highlights(&t);
        assert_eq!(h.all.len(), 1);
        assert_eq!(h.all[0].start(), &Point::new(Line(-1), Column(0)));
        assert_eq!(s.deadline(), None);
        // El resaltado de un carácter ancho cubre sus dos celdas.
        let mut s = regex(&mut t, "京");
        let m = s.highlights(&t).current.unwrap();
        assert_eq!((m.start().column, m.end().column), (Column(2), Column(3)));
        let s = regex(&mut t, r"\bcafé\b");
        assert_eq!(texts(&t, &s), ["café"]);
    }

    #[test]
    fn historial_lleno_recupera_la_actual_aunque_siga_llegando_salida() {
        let mut t = full();
        feed(&mut t, "error a\nok\nerror b\n");
        let mut s = Search::new(1, None);
        s.query = "error".into();
        s.update(&mut t);
        assert_eq!(s.counter(), "2/2");
        assert!(s.highlights(&t).current.is_some());
        feed(&mut t, "y\n");
        assert!(s.highlights(&t).current.is_none());
        assert!(s.deadline().is_some());
        s.reindex(&t);
        // Otra línea antes de dibujar: hay que repasar una vez más, no darse por vencido.
        feed(&mut t, "z\n");
        assert!(s.highlights(&t).current.is_none());
        assert!(s.deadline().is_some());
        assert_eq!(s.counter(), "2/2");
        s.reindex(&t);
        let m = s.highlights(&t).current.unwrap();
        assert_eq!(t.bounds_to_string(*m.start(), *m.end()), "error");
        assert_eq!(s.deadline(), None);
        // Intro con las coordenadas movidas sigue desde la actual, no vuelve a la última.
        feed(&mut t, "w\n");
        s.step(&mut t, true);
        assert_eq!(s.counter(), "1/2");
    }

    #[test]
    fn historial_lleno_el_bloque_sigue_resaltado_sin_repasos() {
        use alacritty_terminal::vte::ansi::{Handler, Hyperlink};
        let mut t = full();
        feed(&mut t, "error fuera\n");
        t.set_hyperlink(Some(Hyperlink {
            id: Some("garbo:p:7".into()),
            uri: crate::blocks::LINK_URI.into(),
        }));
        feed(&mut t, "$ ");
        t.set_hyperlink(None);
        feed(&mut t, "cmd\nerror a\n");
        let mut s = Search::new(1, Some(7));
        s.query = "error".into();
        s.update(&mut t);
        assert_eq!(s.counter(), "1/1");
        for _ in 0..2 {
            feed(&mut t, "y\n");
            let h = s.highlights(&t);
            assert_eq!(h.all.len(), 1, "solo la del bloque");
            let m = h.current.unwrap();
            assert_eq!(
                t.bounds_to_string(Point::new(m.start().line, Column(0)), *m.end()),
                "error"
            );
            assert_eq!((s.counter().as_str(), s.deadline()), ("1/1", None));
        }
        // Cuando el bloque sale del historial, un solo repaso y sin resultados.
        feed(&mut t, &"y\n".repeat(40));
        assert!(s.highlights(&t).all.is_empty());
        assert_eq!(s.counter(), "…");
        let at = s.deadline().expect("un repaso");
        s.highlights(&t);
        assert_eq!(s.deadline(), Some(at));
        s.reindex(&t);
        assert!(s.highlights(&t).all.is_empty());
        assert_eq!(
            (s.counter().as_str(), s.deadline()),
            ("Sin resultados", None)
        );
    }
}
