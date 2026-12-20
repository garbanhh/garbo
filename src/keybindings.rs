//! Atajos de teclado configurables: `accion = "ctrl+shift+t, ctrl+n"`.

use std::collections::HashMap;
use winit::keyboard::{Key, ModifiersState, NamedKey};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    NewTab,
    CloseTab,
    NextTab,
    PrevTab,
    LastTab,
    MoveTabLeft,
    MoveTabRight,
    GotoTab(usize),
    Copy,
    SelectAll,
    SelectVisible,
    Paste,
    FontBigger,
    FontSmaller,
    FontReset,
    ScrollPageUp,
    ScrollPageDown,
    ScrollTop,
    ScrollBottom,
    ClearScrollback,
    ReloadConfig,
    CommandPalette,
    NextTheme,
    PrevBlock,
    NextBlock,
    PrevFailedBlock,
    NextFailedBlock,
    CopyBlockOutput,
    CopyBlockCommand,
    CopyBlock,
    CopyBlockMarkdown,
    Settings,
    /// Editor de aspecto.
    Appearance,
    /// Cambiar el nombre de la pestaña.
    RenameTab,
    ToggleAgents,
    TogglePorts,
    /// Panel de los cambios de git.
    ToggleChanges,
    AgentStats,
    Search,
    SplitRight,
    SplitDown,
    TogglePaneZoom,
    DetachPane,
    FocusLeft,
    FocusRight,
    FocusUp,
    FocusDown,
}

impl Action {
    /// (nombre en config, descripción para la paleta, combinaciones por defecto)
    pub fn all() -> Vec<(Action, &'static str, &'static str, &'static str)> {
        use Action::*;
        let mut v = vec![
            (NewTab, "new_tab", "Nueva pestaña", "ctrl+shift+t"),
            (
                CloseTab,
                "close_tab",
                "Cerrar panel o pestaña",
                "ctrl+shift+w",
            ),
            (
                NextTab,
                "next_tab",
                "Pestaña siguiente",
                "ctrl+tab, ctrl+pagedown",
            ),
            (
                PrevTab,
                "prev_tab",
                "Pestaña anterior",
                "ctrl+shift+tab, ctrl+pageup",
            ),
            (LastTab, "last_tab", "Volver a la última pestaña usada", ""),
            (
                MoveTabLeft,
                "move_tab_left",
                "Mover pestaña a la izquierda",
                "ctrl+shift+pageup",
            ),
            (
                MoveTabRight,
                "move_tab_right",
                "Mover pestaña a la derecha",
                "ctrl+shift+pagedown",
            ),
            (Copy, "copy", "Copiar selección", "ctrl+shift+c"),
            (
                SelectAll,
                "select_all",
                "Seleccionar todo el historial del panel",
                "",
            ),
            (
                SelectVisible,
                "select_visible",
                "Seleccionar la pantalla visible",
                "",
            ),
            // En Windows también Ctrl+V, como en Windows Terminal (y así se pegan capturas en
            // cualquier programa). Ctrl+C copia si hay texto seleccionado (`App::on_key`).
            (
                Paste,
                "paste",
                "Pegar",
                if cfg!(windows) {
                    "ctrl+v, ctrl+shift+v, shift+insert"
                } else {
                    "ctrl+shift+v, shift+insert"
                },
            ),
            (
                FontBigger,
                "font_bigger",
                "Aumentar fuente",
                "ctrl+plus, ctrl+equal",
            ),
            (FontSmaller, "font_smaller", "Reducir fuente", "ctrl+minus"),
            (
                FontReset,
                "font_reset",
                "Tamaño de fuente original",
                "ctrl+0",
            ),
            (
                ScrollPageUp,
                "scroll_page_up",
                "Subir una página",
                "shift+pageup",
            ),
            (
                ScrollPageDown,
                "scroll_page_down",
                "Bajar una página",
                "shift+pagedown",
            ),
            (
                ScrollTop,
                "scroll_top",
                "Ir al principio del historial",
                "shift+home",
            ),
            (ScrollBottom, "scroll_bottom", "Ir al final", "shift+end"),
            (
                ClearScrollback,
                "clear_scrollback",
                "Limpiar historial",
                "ctrl+shift+k",
            ),
            (
                ReloadConfig,
                "reload_config",
                "Recargar configuración",
                "ctrl+shift+r",
            ),
            (
                CommandPalette,
                "command_palette",
                "Paleta de comandos",
                "ctrl+shift+p",
            ),
            (
                NextTheme,
                "next_theme",
                "Cambiar al siguiente tema",
                "ctrl+shift+y",
            ),
            (PrevBlock, "prev_block", "Bloque anterior", "ctrl+shift+up"),
            (
                NextBlock,
                "next_block",
                "Bloque siguiente",
                "ctrl+shift+down",
            ),
            (
                PrevFailedBlock,
                "prev_failed_block",
                "Bloque con error anterior",
                "",
            ),
            (
                NextFailedBlock,
                "next_failed_block",
                "Bloque con error siguiente",
                "",
            ),
            (
                CopyBlockOutput,
                "copy_block_output",
                "Copiar salida del bloque",
                "ctrl+shift+o",
            ),
            (
                CopyBlockCommand,
                "copy_block_command",
                "Copiar comando del bloque",
                "",
            ),
            (CopyBlock, "copy_block", "Copiar bloque entero", ""),
            (
                CopyBlockMarkdown,
                "copy_block_markdown",
                "Copiar bloque como Markdown",
                "",
            ),
            (Settings, "settings", "Ajustes", "ctrl+comma"),
            (Appearance, "appearance", "Editar el aspecto", ""),
            (
                RenameTab,
                "rename_tab",
                "Cambiar el nombre de la pestaña",
                "",
            ),
            (
                ToggleAgents,
                "toggle_agents",
                "Panel de agentes",
                "ctrl+shift+a",
            ),
            (
                TogglePorts,
                "toggle_ports",
                "Panel de puertos",
                "ctrl+shift+e",
            ),
            (
                ToggleChanges,
                "toggle_changes",
                "Cambios de git",
                "ctrl+shift+g",
            ),
            (
                AgentStats,
                "agent_stats",
                "Estadísticas de los agentes",
                "ctrl+shift+s",
            ),
            (Search, "search", "Buscar en el historial", "ctrl+shift+f"),
            (
                SplitRight,
                "split_right",
                "Dividir: panel a la derecha",
                "ctrl+shift+d",
            ),
            (
                SplitDown,
                "split_down",
                "Dividir: panel debajo",
                "ctrl+shift+alt+d",
            ),
            (
                TogglePaneZoom,
                "toggle_pane_zoom",
                "Ampliar o restaurar panel (zoom)",
                "ctrl+shift+enter",
            ),
            (
                DetachPane,
                "detach_pane",
                "Mover panel a una pestaña nueva",
                "",
            ),
            (
                FocusLeft,
                "focus_pane_left",
                "Panel de la izquierda",
                "alt+left",
            ),
            (
                FocusRight,
                "focus_pane_right",
                "Panel de la derecha",
                "alt+right",
            ),
            (FocusUp, "focus_pane_up", "Panel de arriba", "alt+up"),
            (FocusDown, "focus_pane_down", "Panel de abajo", "alt+down"),
        ];
        const GOTO: [&str; 9] = [
            "goto_tab_1",
            "goto_tab_2",
            "goto_tab_3",
            "goto_tab_4",
            "goto_tab_5",
            "goto_tab_6",
            "goto_tab_7",
            "goto_tab_8",
            "goto_tab_9",
        ];
        const GOTO_KEYS: [&str; 9] = [
            "alt+1", "alt+2", "alt+3", "alt+4", "alt+5", "alt+6", "alt+7", "alt+8", "alt+9",
        ];
        for i in 0..9 {
            v.push((GotoTab(i), GOTO[i], "Ir a pestaña", GOTO_KEYS[i]));
        }
        v
    }
}

#[derive(Clone, PartialEq, Eq, Hash, Debug)]
struct Combo {
    mods: ModifiersState,
    key: String,
}

pub struct Keybindings {
    map: HashMap<Combo, Action>,
    /// Para mostrar el atajo en la paleta de comandos.
    pub labels: HashMap<String, String>,
}

fn parse_combo(s: &str) -> Option<Combo> {
    // Una acción sin atajo ("") no es la tecla "+", que sale de partir "ctrl++".
    if s.trim().is_empty() {
        return None;
    }
    let mut mods = ModifiersState::empty();
    let mut key = None;
    for part in s.split('+').map(|p| p.trim().to_lowercase()) {
        match part.as_str() {
            "ctrl" | "control" => mods |= ModifiersState::CONTROL,
            "shift" => mods |= ModifiersState::SHIFT,
            "alt" | "option" => mods |= ModifiersState::ALT,
            "super" | "cmd" | "meta" | "win" => mods |= ModifiersState::SUPER,
            "" => key = Some("plus".to_string()), // "ctrl++"
            k => key = Some(normalize_name(k)),
        }
    }
    Some(Combo { mods, key: key? })
}

fn normalize_name(k: &str) -> String {
    match k {
        "+" => "plus",
        "-" => "minus",
        "=" => "equal",
        "," => "comma",
        "." => "period",
        "pgup" => "pageup",
        "pgdn" => "pagedown",
        "esc" => "escape",
        "return" => "enter",
        "ins" => "insert",
        "del" => "delete",
        other => other,
    }
    .to_string()
}

/// Nombre para enseñar de una combinación de la configuración: `ctrl+shift+pageup` →
/// `Ctrl+Shift+RePág`.
pub fn key_label(spec: &str) -> String {
    let Some(c) = parse_combo(spec) else {
        return spec.trim().to_string();
    };
    let mut out = String::new();
    for (m, name) in [
        (ModifiersState::CONTROL, "Ctrl"),
        (ModifiersState::SHIFT, "Shift"),
        (ModifiersState::ALT, "Alt"),
        (ModifiersState::SUPER, "Super"),
    ] {
        if c.mods.contains(m) {
            out.push_str(name);
            out.push('+');
        }
    }
    let key = match c.key.as_str() {
        "plus" => "+",
        "minus" => "-",
        "equal" => "=",
        "comma" => ",",
        "period" => ".",
        "pageup" => "RePág",
        "pagedown" => "AvPág",
        "home" => "Inicio",
        "end" => "Fin",
        "enter" => "Intro",
        "backspace" => "Retroceso",
        "delete" => "Supr",
        "insert" => "Insert",
        "escape" => "Esc",
        "space" => "Espacio",
        "tab" => "Tab",
        "left" => "←",
        "right" => "→",
        "up" => "↑",
        "down" => "↓",
        other => {
            // Letras y F1…F12 en mayúscula; cualquier otro nombre, con la inicial en mayúscula.
            let mut chars = other.chars();
            if let Some(first) = chars.next() {
                out.extend(first.to_uppercase());
                out.push_str(chars.as_str());
            }
            return out;
        }
    };
    out.push_str(key);
    out
}

/// Nombre normalizado de la tecla pulsada (independiente de Shift para letras).
pub fn key_name(key: &Key) -> Option<String> {
    Some(match key {
        Key::Character(s) => normalize_name(&s.to_lowercase()),
        Key::Named(n) => match n {
            NamedKey::Tab => "tab".into(),
            NamedKey::PageUp => "pageup".into(),
            NamedKey::PageDown => "pagedown".into(),
            NamedKey::Home => "home".into(),
            NamedKey::End => "end".into(),
            NamedKey::Insert => "insert".into(),
            NamedKey::Delete => "delete".into(),
            NamedKey::Enter => "enter".into(),
            NamedKey::Escape => "escape".into(),
            NamedKey::Space => "space".into(),
            NamedKey::Backspace => "backspace".into(),
            NamedKey::ArrowUp => "up".into(),
            NamedKey::ArrowDown => "down".into(),
            NamedKey::ArrowLeft => "left".into(),
            NamedKey::ArrowRight => "right".into(),
            NamedKey::F1 => "f1".into(),
            NamedKey::F2 => "f2".into(),
            NamedKey::F3 => "f3".into(),
            NamedKey::F4 => "f4".into(),
            NamedKey::F5 => "f5".into(),
            NamedKey::F6 => "f6".into(),
            NamedKey::F7 => "f7".into(),
            NamedKey::F8 => "f8".into(),
            NamedKey::F9 => "f9".into(),
            NamedKey::F10 => "f10".into(),
            NamedKey::F11 => "f11".into(),
            NamedKey::F12 => "f12".into(),
            _ => return None,
        },
        _ => return None,
    })
}

impl Keybindings {
    pub fn new(user: &HashMap<String, String>) -> Self {
        let mut map = HashMap::new();
        let actions = Action::all();
        // Primero los de fábrica de lo que no se ha cambiado y después los del usuario: un atajo
        // nuevo de Garbo no le quita la combinación a uno que ya estuviera en la configuración.
        for own in [false, true] {
            for (action, name, _, default) in &actions {
                if user.contains_key(*name) != own {
                    continue;
                }
                let spec = user.get(*name).map_or(*default, String::as_str);
                if spec.trim().eq_ignore_ascii_case("none") {
                    continue;
                }
                for combo in spec.split(',').filter_map(parse_combo) {
                    map.insert(combo, *action);
                }
            }
        }
        let mut kb = Self {
            map,
            labels: HashMap::new(),
        };
        for (action, name, _, default) in actions {
            let spec = user.get(name).map_or(default, String::as_str);
            let first = kb.active(action, spec).next().unwrap_or("").to_string();
            kb.labels.insert(name.to_string(), first);
        }
        for name in user.keys() {
            if !Action::all().iter().any(|(_, n, _, _)| n == name) {
                log::warn!("Acción de atajo desconocida: {name}");
            }
        }
        kb
    }

    /// Las combinaciones de `spec` que de verdad lanzan `action`: ni las que se quedó otra acción
    /// ni las que no se entienden.
    pub fn active<'a>(&'a self, action: Action, spec: &'a str) -> impl Iterator<Item = &'a str> {
        spec.split(',')
            .map(str::trim)
            .filter(move |c| parse_combo(c).is_some_and(|c| self.map.get(&c) == Some(&action)))
    }

    pub fn lookup(&self, key: &Key, mods: ModifiersState) -> Option<Action> {
        let name = key_name(key)?;
        let is_symbol = matches!(key, Key::Character(s) if !s.chars().all(char::is_alphabetic));
        if let Some(a) = self.map.get(&Combo {
            mods,
            key: name.clone(),
        }) {
            return Some(*a);
        }
        // En muchos teclados '+' o '?' requieren Shift: "ctrl+plus" debe funcionar igual.
        if is_symbol && mods.shift_key() {
            return self
                .map
                .get(&Combo {
                    mods: mods - ModifiersState::SHIFT,
                    key: name,
                })
                .copied();
        }
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const CTRL_SHIFT: ModifiersState = ModifiersState::CONTROL.union(ModifiersState::SHIFT);

    fn user(pairs: &[(&str, &str)]) -> HashMap<String, String> {
        pairs
            .iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect()
    }

    #[test]
    fn lo_del_usuario_gana_a_los_de_fabrica() {
        let enter = Key::Named(NamedKey::Enter);
        let kb = Keybindings::new(&HashMap::new());
        assert_eq!(kb.lookup(&enter, CTRL_SHIFT), Some(Action::TogglePaneZoom));
        let kb = Keybindings::new(&user(&[("split_right", "ctrl+shift+enter")]));
        assert_eq!(kb.lookup(&enter, CTRL_SHIFT), Some(Action::SplitRight));
        // La paleta no enseña en el zoom un atajo que ya no es suyo.
        assert_eq!(kb.labels["split_right"], "ctrl+shift+enter");
        assert_eq!(kb.labels["toggle_pane_zoom"], "");
        // Si el usuario se lo da al zoom expresamente, sigue siendo del zoom.
        let kb = Keybindings::new(&user(&[("toggle_pane_zoom", "ctrl+shift+enter")]));
        assert_eq!(kb.lookup(&enter, CTRL_SHIFT), Some(Action::TogglePaneZoom));
    }

    #[test]
    fn una_accion_sin_atajo_no_se_queda_con_el_mas() {
        let mas = Key::Character("+".into());
        for kb in [
            Keybindings::new(&HashMap::new()),
            Keybindings::new(&user(&[("copy_block", ""), ("settings", "ctrl+comma, ")])),
        ] {
            assert_eq!(kb.lookup(&mas, ModifiersState::empty()), None);
            assert_eq!(
                kb.lookup(&mas, ModifiersState::CONTROL),
                Some(Action::FontBigger)
            );
        }
        let kb = Keybindings::new(&user(&[("copy_block", "ctrl++")]));
        assert_eq!(
            kb.lookup(&mas, ModifiersState::CONTROL),
            Some(Action::CopyBlock)
        );
    }
}
