//! Paneles divididos: cada pestaña de la barra (`Group`) reparte su espacio entre uno o varios
//! terminales con un árbol de divisiones. Cada hoja es el `id` de un terminal (`terminal::Tab`).
//!
//! El resto de Garbo sigue trabajando con "el terminal activo" (`State::active`): es el panel con
//! el foco de la pestaña activa.

/// Rectángulo en píxeles: x, y, ancho, alto.
pub type Rect = [f32; 4];

/// Separación entre paneles (en píxeles, ya escalada): ahí va la línea divisoria.
pub fn gap(scale: f32) -> f32 {
    (9.0 * scale).round()
}

#[derive(Clone, Debug, PartialEq)]
pub enum Layout {
    Leaf(u64),
    /// `side`: uno al lado del otro (si no, uno encima del otro). `ratio`: parte del primero.
    Split {
        side: bool,
        ratio: f32,
        a: Box<Layout>,
        b: Box<Layout>,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Dir {
    Left,
    Right,
    Up,
    Down,
}

/// Línea divisoria: su rectángulo (la separación), el área que reparte y dónde está en el árbol.
#[derive(Clone, Debug, PartialEq)]
pub struct Divider {
    pub rect: Rect,
    pub area: Rect,
    pub side: bool,
    /// Camino desde la raíz (`false` = primer hijo).
    pub path: Vec<bool>,
}

pub struct Group {
    pub layout: Layout,
    /// Terminal con el foco.
    pub focus: u64,
    /// Orden de la última salida de esta pestaña, sin depender de su posición ni del panel.
    last_visit: u64,
    /// El árbol siempre conserva el reparto real, incluso con un solo panel visible.
    zoomed: bool,
    /// Nombre puesto a mano (`None`: el automático, lo que se hace en el panel con el foco).
    pub name: Option<String>,
}

/// Se llama al cambiar de pestaña, no de panel. Una marca por grupo abierto y
/// ninguna lista de sesiones cerradas; reordenar una pestaña conserva su marca.
pub fn remember_tab(groups: &mut [Group], current: usize) {
    let last = groups.iter().map(|g| g.last_visit).max().unwrap_or(0);
    if let Some(group) = groups.get_mut(current) {
        group.last_visit = last.saturating_add(1);
    }
}

/// La pestaña visitada más recientemente que no sea la activa y siga abierta.
pub fn last_tab(groups: &[Group], current: usize) -> Option<usize> {
    groups
        .iter()
        .enumerate()
        .filter(|(i, g)| *i != current && g.last_visit != 0)
        .max_by_key(|(_, g)| g.last_visit)
        .map(|(i, _)| i)
}

/// Retira un grupo. Si estaba activo, vuelve al último visitado que sigue abierto;
/// sin historial se escoge la pestaña contigua. Cerrar en segundo plano no roba el foco.
pub fn remove_group(groups: &mut Vec<Group>, current: usize, closed: usize) -> usize {
    let next = if closed == current {
        last_tab(groups, current).unwrap_or(current)
    } else {
        current
    };
    groups.remove(closed);
    next.saturating_sub(usize::from(closed < next))
        .min(groups.len().saturating_sub(1))
}

/// Mueve solo la hoja activa, sin crear ni cerrar el terminal al que apunta.
/// La pestaña de origen sigue abierta y la nueva queda justo después.
pub fn detach_pane(groups: &mut Vec<Group>, current: usize) -> Option<usize> {
    let source = groups.get_mut(current)?;
    let id = source.focus;
    if matches!(source.layout, Layout::Leaf(_)) || !source.layout.contains(id) {
        return None;
    }
    source.remove(id);
    remember_tab(groups, current);
    let next = current + 1;
    groups.insert(next, Group::new(id));
    Some(next)
}

impl Group {
    pub fn new(id: u64) -> Self {
        Self {
            layout: Layout::Leaf(id),
            focus: id,
            last_visit: 0,
            zoomed: false,
            name: None,
        }
    }

    pub fn zoomed(&self) -> bool {
        self.zoomed
    }

    /// Solo para dibujar, redimensionar y determinar la visibilidad. El foco por
    /// dirección y los cierres siguen usando todo el árbol. No se clona el árbol.
    pub fn view(&self) -> std::borrow::Cow<'_, Layout> {
        if self.zoomed {
            std::borrow::Cow::Owned(Layout::Leaf(self.focus))
        } else {
            std::borrow::Cow::Borrowed(&self.layout)
        }
    }

    /// Devuelve si cambió el reparto visible. Un panel único ya ocupa toda la pestaña.
    pub fn toggle_zoom(&mut self) -> bool {
        if matches!(self.layout, Layout::Leaf(_)) {
            return false;
        }
        self.zoomed = !self.zoomed;
        true
    }

    /// Volver a esta pestaña conserva el zoom; ir a un vecino restaura el reparto.
    /// Devuelve si se debe recalcular el tamaño de los terminales.
    pub fn select(&mut self, id: u64) -> bool {
        if self.focus == id || !self.layout.contains(id) {
            return false;
        }
        self.focus = id;
        std::mem::take(&mut self.zoomed)
    }

    pub fn split(&mut self, new: u64, side: bool) {
        if self.layout.split(self.focus, new, side) {
            self.zoomed = false;
            self.focus = new;
        }
    }

    /// Al cerrar (también si termina un shell oculto), muestra el reparto restante.
    /// `false` indica que se ha de retirar el grupo completo.
    pub fn remove(&mut self, id: u64) -> bool {
        let old = std::mem::replace(&mut self.layout, Layout::Leaf(id));
        let next = (self.focus == id).then(|| old.sibling_focus(id)).flatten();
        let Some(rest) = old.remove(id) else {
            return false;
        };
        if let Some(next) = next {
            self.focus = next;
        }
        self.layout = rest;
        self.zoomed = false;
        true
    }
}

fn split_rect(r: Rect, side: bool, ratio: f32, gap: f32) -> (Rect, Rect, Rect) {
    let [x, y, w, h] = r;
    if side {
        let wa = ((w - gap) * ratio).round();
        (
            [x, y, wa, h],
            [x + wa + gap, y, w - wa - gap, h],
            [x + wa, y, gap, h],
        )
    } else {
        let ha = ((h - gap) * ratio).round();
        (
            [x, y, w, ha],
            [x, y + ha + gap, w, h - ha - gap],
            [x, y + ha, w, gap],
        )
    }
}

impl Layout {
    pub fn leaves(&self) -> Vec<u64> {
        match self {
            Layout::Leaf(id) => vec![*id],
            Layout::Split { a, b, .. } => {
                let mut v = a.leaves();
                v.extend(b.leaves());
                v
            }
        }
    }

    pub fn contains(&self, id: u64) -> bool {
        match self {
            Layout::Leaf(l) => *l == id,
            Layout::Split { a, b, .. } => a.contains(id) || b.contains(id),
        }
    }

    /// Hoja del subárbol hermano que toca el borde de la hoja cerrada. Si dos
    /// lo tocan, se elige la primera de arriba a abajo o de izquierda a derecha.
    fn sibling_focus(&self, id: u64) -> Option<u64> {
        let Self::Split { side, a, b, .. } = self else {
            return None;
        };
        if matches!(**a, Self::Leaf(n) if n == id) {
            Some(b.edge(*side, false))
        } else if matches!(**b, Self::Leaf(n) if n == id) {
            Some(a.edge(*side, true))
        } else {
            a.sibling_focus(id).or_else(|| b.sibling_focus(id))
        }
    }

    fn edge(&self, side: bool, far: bool) -> u64 {
        match self {
            Self::Leaf(id) => *id,
            Self::Split {
                side: axis, a, b, ..
            } => {
                if *axis == side && far {
                    b.edge(side, far)
                } else {
                    a.edge(side, far)
                }
            }
        }
    }

    /// Rectángulo de cada terminal dentro de `area`.
    pub fn rects(&self, area: Rect, gap: f32) -> Vec<(u64, Rect)> {
        match self {
            Layout::Leaf(id) => vec![(*id, area)],
            Layout::Split { side, ratio, a, b } => {
                let (ra, rb, _) = split_rect(area, *side, *ratio, gap);
                let mut v = a.rects(ra, gap);
                v.extend(b.rects(rb, gap));
                v
            }
        }
    }

    pub fn dividers(&self, area: Rect, gap: f32) -> Vec<Divider> {
        let mut out = Vec::new();
        self.collect_dividers(area, gap, &mut Vec::new(), &mut out);
        out
    }

    fn collect_dividers(&self, area: Rect, gap: f32, path: &mut Vec<bool>, out: &mut Vec<Divider>) {
        if let Layout::Split { side, ratio, a, b } = self {
            let (ra, rb, rd) = split_rect(area, *side, *ratio, gap);
            out.push(Divider {
                rect: rd,
                area,
                side: *side,
                path: path.clone(),
            });
            path.push(false);
            a.collect_dividers(ra, gap, path, out);
            path.pop();
            path.push(true);
            b.collect_dividers(rb, gap, path, out);
            path.pop();
        }
    }

    /// Parte el panel `target` en dos; el nuevo (`new`) va a la derecha o debajo.
    pub fn split(&mut self, target: u64, new: u64, side: bool) -> bool {
        match self {
            Layout::Leaf(id) if *id == target => {
                *self = Layout::Split {
                    side,
                    ratio: 0.5,
                    a: Box::new(Layout::Leaf(target)),
                    b: Box::new(Layout::Leaf(new)),
                };
                true
            }
            Layout::Leaf(_) => false,
            Layout::Split { a, b, .. } => a.split(target, new, side) || b.split(target, new, side),
        }
    }

    /// Quita el panel `id`; su hermano ocupa su sitio. `None` si no queda nada.
    pub fn remove(self, id: u64) -> Option<Layout> {
        match self {
            Layout::Leaf(l) if l == id => None,
            leaf @ Layout::Leaf(_) => Some(leaf),
            Layout::Split { side, ratio, a, b } => match (a.remove(id), b.remove(id)) {
                (Some(a), Some(b)) => Some(Layout::Split {
                    side,
                    ratio,
                    a: Box::new(a),
                    b: Box::new(b),
                }),
                (Some(only), None) | (None, Some(only)) => Some(only),
                (None, None) => None,
            },
        }
    }

    /// Cambia la proporción de la división en `path` (al arrastrar su línea).
    pub fn set_ratio(&mut self, path: &[bool], value: f32) {
        match (self, path.split_first()) {
            (Layout::Split { ratio, .. }, None) => *ratio = value.clamp(0.1, 0.9),
            (Layout::Split { a, b, .. }, Some((first, rest))) => {
                if *first {
                    b.set_ratio(rest, value)
                } else {
                    a.set_ratio(rest, value)
                }
            }
            _ => {}
        }
    }
}

/// El panel vecino de `from` en la dirección `dir` (el más cercano que se solapa con él).
pub fn neighbor(rects: &[(u64, Rect)], from: u64, dir: Dir) -> Option<u64> {
    let [fx, fy, fw, fh] = rects.iter().find(|(id, _)| *id == from)?.1;
    let (fcx, fcy) = (fx + fw / 2.0, fy + fh / 2.0);
    rects
        .iter()
        .filter(|(id, _)| *id != from)
        .filter_map(|(id, [x, y, w, h])| {
            let overlap_v = y < &(fy + fh) && y + h > fy;
            let overlap_h = x < &(fx + fw) && x + w > fx;
            let dist = match dir {
                Dir::Left if overlap_v && x + w <= fx + 1.0 => fx - (x + w),
                Dir::Right if overlap_v && *x >= fx + fw - 1.0 => x - (fx + fw),
                Dir::Up if overlap_h && y + h <= fy + 1.0 => fy - (y + h),
                Dir::Down if overlap_h && *y >= fy + fh - 1.0 => y - (fy + fh),
                _ => return None,
            };
            // A igual distancia, el más alineado con el centro del panel de partida.
            let off = match dir {
                Dir::Left | Dir::Right => (y + h / 2.0 - fcy).abs(),
                Dir::Up | Dir::Down => (x + w / 2.0 - fcx).abs(),
            };
            Some((dist, off, *id))
        })
        .min_by(|a, b| {
            (a.0, a.1)
                .partial_cmp(&(b.0, b.1))
                .unwrap_or(std::cmp::Ordering::Equal)
        })
        .map(|(_, _, id)| id)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn separar_panel_conserva_terminales_y_pestana_de_origen() {
        let mut groups = vec![Group::new(1), Group::new(2), Group::new(3)];
        groups[1].name = Some("Proyecto".into());
        groups[1].split(4, true);
        groups[1].split(5, false);
        groups[1].layout.set_ratio(&[], 0.63);
        let original = groups[1].layout.clone();
        assert!(groups[1].toggle_zoom());
        remember_tab(&mut groups, 2);

        let next = detach_pane(&mut groups, 1).unwrap();
        assert_eq!(next, 2);
        assert_eq!(groups.len(), 4);
        assert_eq!(groups[0].focus, 1);
        assert_eq!(groups[3].focus, 3);
        assert_eq!(groups[1].name.as_deref(), Some("Proyecto"));
        assert_eq!(groups[1].layout, original.remove(5).unwrap());
        assert!(!groups[1].zoomed());
        assert!(groups[1].layout.contains(groups[1].focus));
        assert_eq!(groups[next].name, None);
        assert_eq!(groups[next].focus, 5);
        assert_eq!(groups[next].layout, Layout::Leaf(5));
        assert!(!groups[next].zoomed());
        assert_eq!(last_tab(&groups, next), Some(1));
        let mut ids: Vec<_> = groups.iter().flat_map(|g| g.layout.leaves()).collect();
        ids.sort_unstable();
        assert_eq!(ids, [1, 2, 3, 4, 5]);
    }

    #[test]
    fn separar_unico_panel_no_hace_nada() {
        let mut groups = vec![Group::new(1)];
        assert_eq!(detach_pane(&mut groups, 0), None);
        assert_eq!(detach_pane(&mut groups, 10), None);
        assert_eq!(groups[0].last_visit, 0);
        assert_eq!(groups.len(), 1);
        groups[0].split(2, true);
        groups[0].select(1);
        assert_eq!(detach_pane(&mut groups, 0), Some(1));
        assert_eq!(groups[0].focus, 2);
        assert_eq!(groups[1].focus, 1);
        assert_eq!(last_tab(&groups, 1), Some(0));
        assert_eq!(detach_pane(&mut groups, 1), None);
        assert_eq!(groups.len(), 2);
        assert_eq!(last_tab(&groups, 1), Some(0));
    }

    #[test]
    fn cerrar_panel_enfoca_al_hermano_no_a_la_primera_sesion() {
        let mut group = Group::new(1);
        group.split(2, true);
        group.split(3, false);
        assert!(group.toggle_zoom());
        assert!(group.remove(3));
        assert_eq!(group.focus, 2);
        assert!(!group.zoomed());
        group.select(1);
        group.split(4, true);
        group.select(2);
        assert!(group.remove(2));
        assert_eq!(
            group.focus, 4,
            "el hermano es un subárbol: elegir su borde derecho"
        );
        assert!(group.remove(1));
        assert_eq!(
            group.focus, 4,
            "cerrar en segundo plano no debe robar el foco"
        );
    }

    #[test]
    fn cerrar_pestana_vuelve_a_la_visitada_tras_reordenar() {
        let mut groups: Vec<_> = (1..=4).map(Group::new).collect();
        remember_tab(&mut groups, 0);
        remember_tab(&mut groups, 3);
        groups.swap(2, 3);
        let next = remove_group(&mut groups, 0, 0);
        assert_eq!(groups[next].focus, 4);
        let same = remove_group(&mut groups, next, 0);
        assert_eq!(
            groups[same].focus, 4,
            "cerrar otra pestaña conserva la activa"
        );
        let next = remove_group(&mut groups, same, same);
        assert_eq!(groups[next].focus, 3, "sin historial queda la contigua");
        assert_eq!(remove_group(&mut groups, next, next), 0);
        assert!(groups.is_empty());
    }

    #[test]
    fn ultima_pestana_alterna_y_descarta_las_cerradas() {
        let mut groups = Vec::new();
        remember_tab(&mut groups, 0);
        assert_eq!(last_tab(&groups, 0), None);
        groups.push(Group::new(1));
        assert_eq!(last_tab(&groups, 0), None);
        remember_tab(&mut groups, 0);
        groups.push(Group::new(2));
        remember_tab(&mut groups, 1);
        groups.push(Group::new(3));
        assert_eq!(last_tab(&groups, 2), Some(1));
        remember_tab(&mut groups, 2);
        assert_eq!(last_tab(&groups, 1), Some(2));
        remember_tab(&mut groups, 1);
        assert_eq!(last_tab(&groups, 2), Some(1));
        groups.remove(1);
        assert_eq!(last_tab(&groups, 1), Some(0));
        groups.remove(0);
        assert_eq!(last_tab(&groups, 0), None);
    }

    #[test]
    fn ultima_pestana_sigue_al_grupo_no_al_panel() {
        let mut groups = [Group::new(1), Group::new(2), Group::new(3)];
        groups[0].name = Some("Compilación".into());
        groups[0].split(4, true);
        groups[0].split(5, false);
        assert!(groups[0].toggle_zoom());
        remember_tab(&mut groups, 0);
        groups.swap(0, 2);
        let i = last_tab(&groups, 1).unwrap();
        assert_eq!(i, 2);
        assert_eq!(groups[i].name.as_deref(), Some("Compilación"));
        assert!(groups[i].zoomed());
        assert_eq!(groups[i].focus, 5);
        assert!(groups[i].remove(5));
        assert!(groups[i].remove(1));
        assert_eq!(last_tab(&groups, 1), Some(i));
        assert_eq!(groups[i].focus, 4);
    }

    #[test]
    fn zoom_conserva_reparto_y_foco_por_pestana() {
        let mut g = Group::new(1);
        assert!(!g.toggle_zoom());
        g.split(2, true);
        g.split(3, false);
        g.layout.set_ratio(&[], 0.62);
        g.layout.set_ratio(&[true], 0.35);
        let original = g.layout.clone();
        let area = [0.0, 0.0, 800.0, 600.0];
        assert!(g.toggle_zoom());
        assert_eq!(g.view().rects(area, 9.0), [(3, area)]);
        assert!(g.view().dividers(area, 9.0).is_empty());
        assert!(!g.view().contains(2));
        assert_eq!(g.layout.leaves(), [1, 2, 3]);
        assert!(!g.select(3));
        assert!(!g.select(77));
        assert!(g.zoomed());
        assert!(g.toggle_zoom());
        assert_eq!(*g.view(), original);
        assert_eq!(g.focus, 3);
        assert!(g.toggle_zoom());
        let next = neighbor(&g.layout.rects(area, 9.0), g.focus, Dir::Up).unwrap();
        assert!(g.select(next));
        assert_eq!(g.focus, 2);
        assert!(!g.zoomed());
        assert_eq!(*g.view(), original);
    }

    #[test]
    fn zoom_se_restaura_al_dividir_o_cerrar() {
        let mut g = Group::new(1);
        g.split(2, true);
        assert!(g.toggle_zoom());
        g.split(3, false);
        assert!(!g.zoomed());
        assert_eq!(g.focus, 3);
        assert!(g.toggle_zoom());
        assert!(g.remove(2));
        assert_eq!(g.focus, 3);
        assert_eq!(g.view().leaves(), [1, 3]);
        assert!(g.toggle_zoom());
        assert!(g.remove(3));
        assert_eq!(g.focus, 1);
        assert!(!g.zoomed());
        assert!(!g.remove(1));
    }

    #[test]
    fn partir_y_quitar() {
        let mut l = Layout::Leaf(1);
        assert!(l.split(1, 2, true));
        assert!(l.split(2, 3, false));
        assert_eq!(l.leaves(), vec![1, 2, 3]);
        // 1 a la izquierda; 2 arriba a la derecha y 3 debajo.
        let r = l.rects([0.0, 0.0, 1009.0, 609.0], 9.0);
        assert_eq!(r[0], (1, [0.0, 0.0, 500.0, 609.0]));
        assert_eq!(r[1], (2, [509.0, 0.0, 500.0, 300.0]));
        assert_eq!(r[2], (3, [509.0, 309.0, 500.0, 300.0]));
        let d = l.dividers([0.0, 0.0, 1009.0, 609.0], 9.0);
        assert_eq!(d.len(), 2);
        assert_eq!(
            (d[0].rect, d[0].side, d[0].path.clone()),
            ([500.0, 0.0, 9.0, 609.0], true, vec![])
        );
        assert_eq!(d[1].path, vec![true]);

        assert_eq!(
            neighbor(&r, 1, Dir::Right),
            Some(2),
            "a igual distancia, el más alto (empate: el primero)"
        );
        assert_eq!(neighbor(&r, 3, Dir::Left), Some(1));
        assert_eq!(neighbor(&r, 3, Dir::Up), Some(2));
        assert_eq!(neighbor(&r, 2, Dir::Down), Some(3));
        assert_eq!(neighbor(&r, 1, Dir::Left), None);

        l.set_ratio(&[true], 0.25);
        let r = l.rects([0.0, 0.0, 1009.0, 609.0], 9.0);
        assert_eq!(r[1].1[3], 150.0);

        let l = l.remove(2).unwrap();
        assert_eq!(l.leaves(), vec![1, 3]);
        assert_eq!(
            l.rects([0.0, 0.0, 1009.0, 609.0], 9.0)[1],
            (3, [509.0, 0.0, 500.0, 609.0]),
            "3 ocupa el sitio de su rama"
        );
        let l = l.remove(1).unwrap();
        assert_eq!(l, Layout::Leaf(3));
        assert_eq!(l.remove(3), None);
    }
}
