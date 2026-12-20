//! Paleta de comandos con búsqueda difusa (Ctrl+Shift+P).

use crate::complete::fold;
use crate::config::Theme;
use crate::keybindings::{Action, Keybindings};
use crate::panes::Group;
use std::cmp::Reverse;
use winit::keyboard::{ModifiersState, NamedKey};

const TAB_PREFIX: &str = "Pestaña: ";

#[derive(Clone, Debug)]
pub enum Item {
    Action(Action),
    Theme(&'static str),
    /// Id estable del panel que tenía el foco al abrir la paleta.
    Tab(u64),
}

/// Destino bajo el puntero. El índice es el de la lista *filtrada*.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PointerHit {
    Outside,
    Panel,
    Row(usize),
}

pub struct Entry {
    pub label: String,
    pub hint: String,
    pub item: Item,
}

pub struct Palette {
    pub query: String,
    pub selected: usize,
    entries: Vec<Entry>,
    // Las pestañas siempre van detrás de las acciones y temas. El filtro
    // con @ se salta ese prefijo sin recorrerlo siquiera.
    first_tab: usize,
    pub filtered: Vec<usize>,
    // Se reutilizan al escribir y borrar. No se guarda una segunda copia
    // de cada etiqueta ni se reserva un vector de caracteres por candidato.
    needle: Vec<char>,
    scored: Vec<(bool, Reverse<i32>, usize)>,
    /// Rueda acumulada (fracciones de elemento).
    wheel: f32,
    pressed: Option<PointerHit>,
}

pub const MAX_VISIBLE: usize = 10;

/// No usar el número mostrado para navegar: el orden puede cambiar, o el
/// shell puede terminar mientras se filtra. El árbol incluye los paneles sin zoom.
pub fn tab_index(groups: &[Group], id: u64) -> Option<usize> {
    groups.iter().position(|g| g.layout.contains(id))
}

impl Palette {
    pub fn new(kb: &Keybindings, tabs: impl IntoIterator<Item = (usize, u64, String)>) -> Self {
        let mut entries: Vec<Entry> = Action::all()
            .into_iter()
            .filter(|(a, ..)| !matches!(a, Action::GotoTab(_) | Action::CommandPalette))
            .map(|(a, name, desc, _)| Entry {
                label: desc.to_string(),
                hint: kb.labels.get(name).cloned().unwrap_or_default(),
                item: Item::Action(a),
            })
            .collect();
        for &t in Theme::names() {
            entries.push(Entry {
                label: format!("Tema: {}", Theme::display_name(t)),
                hint: String::new(),
                item: Item::Theme(t),
            });
        }
        let first_tab = entries.len();
        for (number, id, title) in tabs {
            entries.push(Entry {
                label: format!("{TAB_PREFIX}{title}"),
                hint: format!("@{number}"),
                item: Item::Tab(id),
            });
        }
        Self {
            query: String::new(),
            selected: 0,
            filtered: (0..entries.len()).collect(),
            entries,
            first_tab,
            needle: Vec::new(),
            scored: Vec::new(),
            wheel: 0.0,
            pressed: None,
        }
    }

    pub fn refilter(&mut self) {
        self.selected = 0;
        self.wheel = 0.0;
        self.filtered.clear();
        // La misma fila podría representar otra acción tras cambiar el filtro.
        self.pressed = None;

        let tab_query = self.query.trim_start().strip_prefix('@').map(str::trim);
        let q = tab_query.unwrap_or(&self.query);
        let start = if tab_query.is_some() {
            self.first_tab
        } else {
            0
        };
        let candidates = start..self.entries.len();
        if q.is_empty() {
            // El orden de alta ya es el desempate de una consulta vacía.
            self.filtered.extend(candidates);
            return;
        }
        if tab_query.is_some() && q.bytes().all(|b| b.is_ascii_digit()) {
            // @2 va a la segunda, no a la 12 ni a un título que contenga 2.
            self.filtered
                .extend(candidates.filter(|&i| self.entries[i].hint.strip_prefix('@') == Some(q)));
            return;
        }

        self.needle.clear();
        self.needle
            .extend(q.chars().map(fold).filter(|c| !c.is_whitespace()));
        self.scored.clear();
        for i in candidates {
            let entry = &self.entries[i];
            let text = if tab_query.is_some() {
                entry.label.strip_prefix(TAB_PREFIX).unwrap_or(&entry.label)
            } else {
                &entry.label
            };
            if let Some(score) = fuzzy(&self.needle, text) {
                // Las pestañas no desplazan acciones ni temas en la búsqueda normal.
                self.scored.push((i >= self.first_tab, Reverse(score), i));
            }
        }
        self.scored.sort_unstable();
        self.filtered.extend(self.scored.iter().map(|&(_, _, i)| i));
    }

    /// Solo consume las teclas de navegación y borrado. Intro y Esc los maneja la ventana.
    pub fn handle_key(&mut self, key: NamedKey, mods: ModifiersState) -> bool {
        let last = self.filtered.len().saturating_sub(1);
        match key {
            NamedKey::ArrowUp => self.move_sel(-1),
            NamedKey::ArrowDown => self.move_sel(1),
            NamedKey::Tab => self.move_sel(if mods.shift_key() { -1 } else { 1 }),
            NamedKey::Home => self.selected = 0,
            NamedKey::End => self.selected = last,
            NamedKey::PageUp => self.selected = self.selected.saturating_sub(MAX_VISIBLE),
            NamedKey::PageDown => {
                self.selected = self.selected.saturating_add(MAX_VISIBLE).min(last)
            }
            NamedKey::Backspace => {
                if mods.control_key() {
                    // Al borrar la última palabra del título se mantiene el modo de pestañas.
                    // Otro Ctrl+Retroceso sobre «@» solo vuelve a la paleta completa.
                    let body = self
                        .query
                        .trim_start()
                        .strip_prefix('@')
                        .filter(|s| !s.trim().is_empty())
                        .unwrap_or(&self.query);
                    let prefix = self.query.len() - body.len();
                    let rest = body
                        .trim_end()
                        .trim_end_matches(|c: char| !c.is_whitespace());
                    self.query.truncate(prefix + rest.len());
                } else {
                    self.query.pop();
                }
                self.refilter();
            }
            _ => return false,
        }
        true
    }

    /// Un clic necesita pulsar y soltar en el mismo destino. Al cerrar o activar en la
    /// suelta, tampoco se manda una suelta huérfana al terminal de debajo.
    pub fn click(&mut self, hit: PointerHit, pressed: bool) -> Option<PointerHit> {
        if pressed {
            self.pressed = Some(hit);
            None
        } else {
            self.pressed
                .take()
                .filter(|old| *old == hit && hit != PointerHit::Panel)
        }
    }

    pub fn entry(&self, idx_in_filtered: usize) -> Option<&Entry> {
        self.filtered
            .get(idx_in_filtered)
            .map(|&i| &self.entries[i])
    }

    pub fn current(&self) -> Option<Item> {
        self.entry(self.selected).map(|e| e.item.clone())
    }

    /// Acumula la rueda y devuelve cuántos elementos enteros hay que avanzar (positivo = arriba).
    pub fn wheel(&mut self, steps: f32) -> i32 {
        self.wheel += steps;
        let n = self.wheel.trunc() as i32;
        self.wheel -= n as f32;
        n
    }

    pub fn move_sel(&mut self, delta: i32) {
        let n = self.filtered.len() as i32;
        if n > 0 {
            self.selected = (self.selected as i32 + delta).rem_euclid(n) as usize;
        }
    }

    /// Primer elemento visible para que la selección siempre quede en pantalla.
    pub fn scroll_start(&self, visible: usize) -> usize {
        self.selected.saturating_sub(visible.saturating_sub(1))
    }
}

/// Coincidencia por subsecuencia sin distinguir mayúsculas ni tildes; premia letras consecutivas
/// e inicios de palabra.
fn fuzzy(needle: &[char], text: &str) -> Option<i32> {
    let mut chars = text.chars();
    let mut score = 0;
    let mut prev_match = false;
    let mut word_start = true;
    for &qc in needle {
        loop {
            let c = chars.next()?;
            let at_start = word_start;
            word_start = c == ' ';
            let tc = if c.is_ascii() {
                c.to_ascii_lowercase()
            } else {
                fold(c)
            };
            if tc == qc {
                score += 1 + 3 * i32::from(prev_match) + 5 * i32::from(at_start);
                prev_match = true;
                break;
            }
            prev_match = false;
        }
    }
    // Solo se cuenta el texto completo si la subsecuencia coincidió.
    Some(score - text.chars().count() as i32 / 8)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn palette() -> Palette {
        Palette::new(
            &Keybindings::new(&Default::default()),
            [
                (1, 41, "Nueva pestaña".into()),
                (2, 73, "Compilación".into()),
                (12, 88, "Compilación 2".into()),
            ],
        )
    }

    // Inicio banco: filtro de paleta
    #[test]
    #[ignore = "medición manual de CPU con títulos sintéticos"]
    fn bench_filtro_paleta() {
        use std::{hint::black_box, time::Instant};

        let queries = [
            "",
            "p",
            "copiar",
            "nueva pestana",
            "@",
            "@compilacion",
            "@terminal rs",
            "@222",
            "texto sin coincidencia",
        ];
        for count in [0, 240] {
            let tabs = (1..=count).map(|i| {
                (
                    i,
                    i as u64,
                    format!("Compilación {i} · src/búsqueda/terminal.rs"),
                )
            });
            let mut p = Palette::new(&Keybindings::new(&Default::default()), tabs);
            let mut pass = || {
                let mut checksum = 0usize;
                for q in queries {
                    p.query.clear();
                    p.query.push_str(black_box(q));
                    p.refilter();
                    let ids = black_box(&p.filtered);
                    checksum = checksum.wrapping_mul(31).wrapping_add(ids.len());
                    checksum ^= ids.first().copied().unwrap_or(0);
                }
                checksum
            };
            let expected = pass();
            const ROUNDS: usize = 90;
            let start = Instant::now();
            for _ in 0..ROUNDS {
                assert_eq!(black_box(pass()), expected);
            }
            eprintln!(
                "paleta filtro: {count} pestañas, {} ns/refiltrado, control={expected}",
                start.elapsed().as_nanos() / (ROUNDS * queries.len()) as u128
            );
        }
    }
    // Fin banco: filtro de paleta

    #[test]
    fn filtra_por_titulo_y_numero_sin_quitar_prioridad_a_las_acciones() {
        let mut p = palette();
        p.query = "nueva pestana".into();
        p.refilter();
        assert!(matches!(p.current(), Some(Item::Action(Action::NewTab))));
        p.query = "@nueva pestana".into();
        p.refilter();
        assert!(matches!(p.current(), Some(Item::Tab(41))));
        p.query = "@ COMPILACION".into();
        p.refilter();
        assert_eq!(p.filtered.len(), 2);
        assert!(matches!(p.current(), Some(Item::Tab(73))));
        p.move_sel(1);
        assert!(matches!(p.current(), Some(Item::Tab(88))));
        p.query = "@2".into();
        p.refilter();
        assert_eq!(p.filtered.len(), 1);
        assert!(matches!(p.current(), Some(Item::Tab(73))));
        p.query = "@99".into();
        p.refilter();
        assert!(p.current().is_none());
    }

    #[test]
    fn arroba_lista_pestanas_en_orden_y_la_busqueda_normal_admite_titulos() {
        let mut p = palette();
        p.query = "@".into();
        p.refilter();
        assert_eq!(p.filtered.len(), 3);
        assert_eq!(p.entry(1).unwrap().label, "Pestaña: Compilación");
        assert_eq!(p.entry(2).unwrap().hint, "@12");
        p.query = "compilacion 2".into();
        p.refilter();
        assert!(matches!(p.current(), Some(Item::Tab(88))));
        p.query = "estadisticas".into();
        p.refilter();
        assert!(matches!(
            p.current(),
            Some(Item::Action(Action::AgentStats))
        ));
    }

    #[test]
    fn puntuacion_sin_copias_conserva_unicode_y_desempates() {
        // Referencia independiente: localiza cada letra en el sufijo que queda.
        fn reference(q: &str, text: &str) -> Option<i32> {
            let folded: Vec<_> = text.chars().map(fold).collect();
            let mut used = 0;
            let mut score = 0;
            for c in q.chars().map(fold).filter(|c| !c.is_whitespace()) {
                let i = used + folded[used..].iter().position(|&x| x == c)?;
                score += 1;
                if used > 0 && i == used {
                    score += 3;
                }
                if i == 0 || folded[i - 1] == ' ' {
                    score += 5;
                }
                used = i + 1;
            }
            Some(score - folded.len() as i32 / 8)
        }
        for q in ["á", "A A", "  ", "🦀 Ñ", "ç", "tab", "İi", "東京", "zz"] {
            let needle: Vec<_> = q.chars().map(fold).filter(|c| !c.is_whitespace()).collect();
            for label in [
                "",
                "A A",
                "AAb",
                "CTRL+Tab",
                "€ 🦀 año",
                "Ç 🦀",
                "東京 İi",
                "Á123456",
                "Á1234567",
                "Á123456789012345",
            ] {
                assert_eq!(fuzzy(&needle, label), reference(q, label), "{q}: {label}");
            }
        }
        let mut p = Palette::new(
            &Keybindings::new(&Default::default()),
            [(3, 42, "Árbol".into()), (4, 43, "Arbol".into())],
        );
        for query in ["@arbol", " @ ARBOL ", "@", "@árbol"] {
            p.query = query.into();
            p.refilter();
            assert!(matches!(p.current(), Some(Item::Tab(42))));
            assert!(matches!(p.entry(1).map(|e| &e.item), Some(Item::Tab(43))));
        }
        p.query = "@03".into();
        p.refilter();
        assert!(p.filtered.is_empty());
        // Con solo espacios se sigue penalizando la longitud; sin texto no.
        p.query = "   ".into();
        p.refilter();
        let mut expected: Vec<_> = (0..p.entries.len()).collect();
        expected.sort_by_key(|&i| (i >= p.first_tab, p.entries[i].label.chars().count() / 8));
        assert_eq!(p.filtered, expected);
        p.query.clear();
        p.refilter();
        assert!(p.filtered.iter().copied().eq(0..p.entries.len()));
    }

    #[test]
    fn recorre_paginas_y_extremos_sin_saltar_al_otro_lado() {
        let mut p = palette();
        let plain = ModifiersState::empty();
        assert!(p.filtered.len() > MAX_VISIBLE);
        let last = p.filtered.len() - 1;
        assert!(p.handle_key(NamedKey::PageUp, plain));
        assert_eq!(p.selected, 0);
        p.handle_key(NamedKey::PageDown, plain);
        assert_eq!(p.selected, MAX_VISIBLE);
        for visible in [1, 2, 4, MAX_VISIBLE] {
            let start = p.scroll_start(visible);
            assert!((start..start + visible).contains(&p.selected));
        }
        assert_eq!(p.scroll_start(0), p.selected);
        p.handle_key(NamedKey::End, plain);
        assert_eq!(p.selected, last);
        p.handle_key(NamedKey::PageDown, plain);
        assert_eq!(p.selected, last);
        p.handle_key(NamedKey::PageUp, plain);
        assert_eq!(p.selected, last - MAX_VISIBLE);
        p.handle_key(NamedKey::Home, plain);
        assert_eq!(p.selected, 0);
        p.handle_key(NamedKey::Tab, ModifiersState::SHIFT);
        assert_eq!(p.selected, last);
        p.handle_key(NamedKey::Tab, plain);
        assert_eq!(p.selected, 0);
        assert!(!p.handle_key(NamedKey::Enter, plain));
        assert!(!p.handle_key(NamedKey::Escape, plain));
    }

    #[test]
    fn paginas_acotadas_en_pestanas_y_filtro_sin_resultados() {
        let mut p = palette();
        let plain = ModifiersState::empty();
        p.query = "@".into();
        p.refilter();
        p.handle_key(NamedKey::PageDown, plain);
        assert!(matches!(p.current(), Some(Item::Tab(88))));
        p.handle_key(NamedKey::PageUp, plain);
        assert!(matches!(p.current(), Some(Item::Tab(41))));
        p.query = "@99".into();
        p.refilter();
        for key in [
            NamedKey::Home,
            NamedKey::End,
            NamedKey::PageUp,
            NamedKey::PageDown,
            NamedKey::Tab,
        ] {
            p.handle_key(key, plain);
            assert_eq!(p.selected, 0);
            assert!(p.current().is_none());
        }
    }

    #[test]
    fn borra_por_palabras_sin_salir_del_filtro_de_pestanas() {
        let mut p = palette();
        p.query = "@Compilación  🦀  ".into();
        p.refilter();
        let ctrl = ModifiersState::CONTROL;
        p.handle_key(NamedKey::Backspace, ctrl);
        assert_eq!(p.query, "@Compilación  ");
        assert!(matches!(p.current(), Some(Item::Tab(73))));
        p.handle_key(NamedKey::Backspace, ctrl);
        assert_eq!(p.query, "@");
        assert_eq!(p.filtered.len(), 3);
        p.handle_key(NamedKey::Backspace, ctrl);
        assert_eq!(p.query, "");
        assert!(matches!(p.current(), Some(Item::Action(_))));
        p.query = "abrir menú".into();
        p.handle_key(NamedKey::Backspace, ModifiersState::empty());
        assert_eq!(p.query, "abrir men");
        p.handle_key(NamedKey::Backspace, ctrl);
        assert_eq!(p.query, "abrir ");
        p.handle_key(NamedKey::Backspace, ctrl);
        p.handle_key(NamedKey::Backspace, ctrl);
        assert_eq!(p.query, "");
    }

    #[test]
    fn clic_en_resultado_no_se_confunde_al_arrastrar_o_filtrar() {
        use PointerHit::{Outside, Panel, Row};
        let mut p = palette();
        assert_eq!(p.click(Row(3), false), None);
        for (start, end, result) in [
            (Row(1), Row(1), Some(Row(1))),
            (Row(1), Row(2), None),
            (Row(1), Outside, None),
            (Outside, Row(0), None),
            (Panel, Panel, None),
            (Outside, Outside, Some(Outside)),
        ] {
            assert_eq!(p.click(start, true), None);
            assert_eq!(p.click(end, false), result);
        }
        p.click(Row(0), true);
        p.query = "@2".into();
        p.refilter();
        assert_eq!(p.click(Row(0), false), None);
        p.click(Row(0), true);
        assert!(matches!(
            p.click(Row(0), false)
                .and_then(|_| p.entry(0))
                .map(|e| &e.item),
            Some(Item::Tab(_))
        ));
    }

    #[test]
    fn reordenar_no_cambia_el_destino_y_cerrar_no_abre_otro() {
        let mut groups = [Group::new(41), Group::new(73)];
        assert_eq!(tab_index(&groups, 73), Some(1));
        groups.swap(0, 1);
        groups[0].split(90, true);
        assert!(groups[0].toggle_zoom());
        assert_eq!(tab_index(&groups, 73), Some(0));
        assert_eq!(groups[0].view().leaves(), vec![90]);
        assert!(groups[0].remove(73));
        assert_eq!(tab_index(&groups, 73), None);
    }
}
