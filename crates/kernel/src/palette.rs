//! The command palette: the kernel's own commands and those the enabled plugins declare.

use onedesk_protocol::*;

use crate::kernel::Inner;

impl Inner {
    pub fn palette(&self) -> Vec<PaletteCommand> {
        let core = Label::Text("core".into());
        let k = |id: &str, icon: &str| PaletteCommand {
            id: id.into(),
            label: Label::Text(id.into()),
            icon: Some(icon.into()),
            group: core.clone(),
            shortcut: None,
            keywords: None,
        };
        let mut out = vec![
            k("node.newGroup", "folder-plus"),
            k("env.newChild", "plus"),
            k("open.audit", "scroll-text"),
            k("open.deleted", "trash-2"),
        ];
        for p in self.registry.plugins().iter().filter(|p| self.plugin_enabled(&p.id)) {
            let group = p.label(&p.manifest.name);
            // D296: only commands that ask for it; node commands stay in their context menus.
            for c in p.manifest.contributes.commands.iter().filter(|c| c.palette) {
                out.push(PaletteCommand {
                    id: p.full(&c.id),
                    label: p.label(&c.label),
                    icon: c.icon.clone(),
                    group: group.clone(),
                    shortcut: None,
                    keywords: None,
                });
            }
            for n in &p.manifest.contributes.menus.new {
                if let Some(d) = p.kind(n) {
                    out.push(PaletteCommand {
                        id: format!("new:{}", p.full(n)),
                        label: p.label(&d.label),
                        icon: Some(d.icon.clone()),
                        group: group.clone(),
                        shortcut: None,
                        keywords: None,
                    });
                }
            }
        }
        out
    }
}
