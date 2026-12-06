//! Configurable, per-workspace panel layout (plan §3 "Distribución propuesta").
//!
//! The layout is data, not drawing: it records which panels are visible and
//! how much space each one wants, and turns that into Ratatui constraints. It
//! is [`serde`]-serializable so each workspace can persist its own arrangement
//! (see [`Layouts`]); the storage layer owns the actual file.

use std::collections::BTreeMap;

use ratatui::layout::Constraint;
use serde::{Deserialize, Serialize};

/// Smallest and largest flex weight a panel may take.
pub const MIN_WEIGHT: u16 = 1;
/// Largest flex weight a panel may take.
pub const MAX_WEIGHT: u16 = 100;

/// A dockable panel in the VELTOR workspace.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum PanelKind {
    /// File explorer.
    Explorer,
    /// Code editor.
    Editor,
    /// Git status / history.
    Git,
    /// System monitor.
    Monitor,
    /// Terminal sessions.
    Terminal,
}

impl PanelKind {
    /// Every panel kind.
    pub const ALL: [PanelKind; 5] = [
        PanelKind::Explorer,
        PanelKind::Editor,
        PanelKind::Git,
        PanelKind::Monitor,
        PanelKind::Terminal,
    ];

    /// A short, human-readable title for the panel.
    pub fn title(self) -> &'static str {
        match self {
            PanelKind::Explorer => "EXPLORER",
            PanelKind::Editor => "EDITOR",
            PanelKind::Git => "GIT",
            PanelKind::Monitor => "MONITOR",
            PanelKind::Terminal => "TERMINAL",
        }
    }
}

/// A panel together with its visibility and flex weight.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Panel {
    /// Which panel this is.
    pub kind: PanelKind,
    /// Whether it is currently shown.
    pub visible: bool,
    /// Flex weight relative to the other visible panels (clamped to
    /// [`MIN_WEIGHT`]..=[`MAX_WEIGHT`]).
    pub weight: u16,
}

/// The arrangement of panels for one workspace.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorkspaceLayout {
    /// Panels in display order.
    pub panels: Vec<Panel>,
}

impl Default for WorkspaceLayout {
    fn default() -> Self {
        let p = |kind, weight| Panel {
            kind,
            visible: true,
            weight,
        };
        Self {
            panels: vec![
                p(PanelKind::Explorer, 1),
                p(PanelKind::Editor, 2),
                p(PanelKind::Git, 1),
                p(PanelKind::Monitor, 1),
                p(PanelKind::Terminal, 2),
            ],
        }
    }
}

impl WorkspaceLayout {
    fn panel_mut(&mut self, kind: PanelKind) -> Option<&mut Panel> {
        self.panels.iter_mut().find(|p| p.kind == kind)
    }

    /// Whether `kind` is present and currently visible.
    pub fn is_visible(&self, kind: PanelKind) -> bool {
        self.panels.iter().any(|p| p.kind == kind && p.visible)
    }

    /// Show or hide `kind`. Returns the new visibility, or `None` if the panel
    /// is not part of this layout.
    pub fn set_visible(&mut self, kind: PanelKind, visible: bool) -> Option<bool> {
        let panel = self.panel_mut(kind)?;
        panel.visible = visible;
        Some(panel.visible)
    }

    /// Flip the visibility of `kind`. Returns the new visibility, or `None` if
    /// the panel is not part of this layout.
    pub fn toggle(&mut self, kind: PanelKind) -> Option<bool> {
        let panel = self.panel_mut(kind)?;
        panel.visible = !panel.visible;
        Some(panel.visible)
    }

    /// Set the flex weight of `kind`, clamped to the allowed range.
    pub fn set_weight(&mut self, kind: PanelKind, weight: u16) -> Option<u16> {
        let panel = self.panel_mut(kind)?;
        panel.weight = weight.clamp(MIN_WEIGHT, MAX_WEIGHT);
        Some(panel.weight)
    }

    /// Grow or shrink the flex weight of `kind` by `delta`, saturating at the
    /// allowed range. Returns the new weight, or `None` if absent.
    pub fn resize(&mut self, kind: PanelKind, delta: i32) -> Option<u16> {
        let current = self.panels.iter().find(|p| p.kind == kind)?.weight;
        let next =
            (i32::from(current) + delta).clamp(i32::from(MIN_WEIGHT), i32::from(MAX_WEIGHT)) as u16;
        self.set_weight(kind, next)
    }

    /// The visible panels, in display order.
    pub fn visible_panels(&self) -> impl Iterator<Item = &Panel> {
        self.panels.iter().filter(|p| p.visible)
    }

    /// Ratatui constraints for the visible panels, in display order. Empty when
    /// every panel is hidden (the caller should then show a placeholder).
    pub fn constraints(&self) -> Vec<Constraint> {
        self.visible_panels()
            .map(|p| Constraint::Fill(p.weight))
            .collect()
    }
}

/// Per-workspace layouts, keyed by workspace name. This is the unit that gets
/// persisted so that each workspace reopens with its own arrangement.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Layouts {
    #[serde(default)]
    per_workspace: BTreeMap<String, WorkspaceLayout>,
}

impl Layouts {
    /// The layout stored for `workspace`, or the default arrangement if none
    /// has been saved yet.
    pub fn get(&self, workspace: &str) -> WorkspaceLayout {
        self.per_workspace
            .get(workspace)
            .cloned()
            .unwrap_or_default()
    }

    /// A mutable handle to `workspace`'s layout, inserting the default first if
    /// it has none yet.
    pub fn entry(&mut self, workspace: &str) -> &mut WorkspaceLayout {
        self.per_workspace.entry(workspace.to_owned()).or_default()
    }

    /// Replace the layout stored for `workspace`.
    pub fn set(&mut self, workspace: &str, layout: WorkspaceLayout) {
        self.per_workspace.insert(workspace.to_owned(), layout);
    }

    /// How many workspaces have a saved layout.
    pub fn len(&self) -> usize {
        self.per_workspace.len()
    }

    /// Whether no workspace has a saved layout yet.
    pub fn is_empty(&self) -> bool {
        self.per_workspace.is_empty()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_layout_shows_every_panel() {
        let layout = WorkspaceLayout::default();
        assert_eq!(layout.panels.len(), PanelKind::ALL.len());
        for kind in PanelKind::ALL {
            assert!(layout.is_visible(kind), "{kind:?} hidden by default");
        }
        assert_eq!(layout.constraints().len(), PanelKind::ALL.len());
    }

    #[test]
    fn toggling_hides_and_drops_from_constraints() {
        let mut layout = WorkspaceLayout::default();
        assert_eq!(layout.toggle(PanelKind::Monitor), Some(false));
        assert!(!layout.is_visible(PanelKind::Monitor));
        assert_eq!(layout.constraints().len(), PanelKind::ALL.len() - 1);
        assert_eq!(layout.toggle(PanelKind::Monitor), Some(true));
        assert!(layout.is_visible(PanelKind::Monitor));
    }

    #[test]
    fn resize_clamps_to_range() {
        let mut layout = WorkspaceLayout::default();
        assert_eq!(layout.resize(PanelKind::Editor, 5), Some(7));
        assert_eq!(layout.resize(PanelKind::Editor, -100), Some(MIN_WEIGHT));
        assert_eq!(layout.set_weight(PanelKind::Editor, 9999), Some(MAX_WEIGHT));
    }

    #[test]
    fn layout_persists_per_workspace() {
        let mut layouts = Layouts::default();
        assert!(layouts.is_empty());

        // Customize one workspace; the other keeps the default.
        let api = layouts.entry("api-service");
        api.toggle(PanelKind::Monitor);
        api.set_weight(PanelKind::Terminal, 5);

        // Round-trip through serde, as the storage layer would.
        let json = serde_json::to_string(&layouts).unwrap();
        let restored: Layouts = serde_json::from_str(&json).unwrap();

        let api = restored.get("api-service");
        assert!(!api.is_visible(PanelKind::Monitor));
        assert_eq!(
            api.panels
                .iter()
                .find(|p| p.kind == PanelKind::Terminal)
                .unwrap()
                .weight,
            5
        );
        // An untouched workspace falls back to the default arrangement.
        let other = restored.get("web-app");
        assert_eq!(other, WorkspaceLayout::default());
    }
}
