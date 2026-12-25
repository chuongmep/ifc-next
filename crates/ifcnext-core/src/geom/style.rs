//! Colours: styles of representation items, material colours of products and
//! the default per entity type.

use super::{ArgsExt, Kernel, Rgba};
use crate::{attr, FxMap, FxSet};
use rayon::prelude::*;

/// Default colours per entity type (used when no style is assigned).
pub fn default_color(ty: &str) -> Rgba {
    match ty {
        "IFCWALL" | "IFCWALLSTANDARDCASE" | "IFCWALLELEMENTEDCASE" => [0.8, 0.8, 0.8, 1.0],
        "IFCSLAB" | "IFCSLABSTANDARDCASE" | "IFCSLABELEMENTEDCASE" | "IFCCOVERING" => [0.4, 0.4, 0.4, 1.0],
        "IFCWINDOW" | "IFCWINDOWSTANDARDCASE" => [0.75, 0.8, 0.75, 0.3],
        "IFCDOOR" | "IFCDOORSTANDARDCASE" => [0.55, 0.3, 0.15, 1.0],
        "IFCROOF" => [0.24, 0.08, 0.04, 1.0],
        "IFCSPACE" => [0.6, 0.6, 0.6, 0.2],
        "IFCOPENINGELEMENT" => [0.2, 0.2, 0.9, 0.3],
        "IFCBEAM" | "IFCCOLUMN" | "IFCMEMBER" | "IFCBEAMSTANDARDCASE" | "IFCCOLUMNSTANDARDCASE" | "IFCMEMBERSTANDARDCASE" => {
            [0.6, 0.6, 0.65, 1.0]
        }
        "IFCSTAIR" | "IFCSTAIRFLIGHT" | "IFCRAMP" | "IFCRAMPFLIGHT" | "IFCRAILING" => [0.75, 0.7, 0.6, 1.0],
        "IFCFURNISHINGELEMENT" | "IFCFURNITURE" => [0.75, 0.6, 0.4, 1.0],
        "IFCSITE" | "IFCGEOGRAPHICELEMENT" => [0.75, 0.8, 0.65, 1.0],
        "IFCPLATE" | "IFCCURTAINWALL" => [0.7, 0.75, 0.8, 0.5],
        _ => [0.7, 0.7, 0.7, 1.0],
    }
}

impl Kernel<'_> {
    /// The first colour found under style `id`. `seen`: the styles already
    /// looked into, so that one listed many times is read once.
    fn colour_of_style(&self, id: u64, depth: usize, seen: &mut FxSet<u64>) -> Option<Rgba> {
        if depth > 6 || !seen.insert(id) {
            return None;
        }
        let (ty, a) = self.type_and_args(id).ok()?;
        match ty {
            "IFCPRESENTATIONSTYLEASSIGNMENT" => a.at(0).as_refs().into_iter().find_map(|s| self.colour_of_style(s, depth + 1, seen)),
            "IFCSURFACESTYLE" => a.at(2).as_refs().into_iter().find_map(|s| self.colour_of_style(s, depth + 1, seen)),
            "IFCSURFACESTYLESHADING" | "IFCSURFACESTYLERENDERING" => {
                let (cty, c) = self.type_and_args(a.opt_reference(0)?).ok()?;
                if cty != "IFCCOLOURRGB" {
                    return None;
                }
                let t = a.opt_number(1).unwrap_or(0.0).clamp(0.0, 1.0);
                let ch = |i: usize| c.opt_number(i).unwrap_or(0.8).clamp(0.0, 1.0) as f32;
                Some([ch(1), ch(2), ch(3), (1.0 - t) as f32])
            }
            "IFCSTYLEDITEM" => a.at(1).as_refs().into_iter().find_map(|s| self.colour_of_style(s, depth + 1, seen)),
            _ => None,
        }
    }

    pub(super) fn read_styles(&mut self) {
        let m = self.model;
        let styled: Vec<(u64, Rgba)> = m
            .by_type("IFCSTYLEDITEM")
            .collect::<Vec<_>>()
            .par_iter()
            .filter_map(|e| {
                let a = e.args().ok()?;
                Some((a.opt_reference(0)?, self.colour_of_style(e.id(), 0, &mut FxSet::default())?))
            })
            .collect();
        self.styles = styled.into_iter().collect();
        // material colours (IfcMaterialDefinitionRepresentation)
        let mut mat: FxMap<u64, Rgba> = FxMap::default();
        for e in m.by_type("IFCMATERIALDEFINITIONREPRESENTATION") {
            let Ok(a) = e.args() else { continue };
            let Some(mid) = a.opt_reference(3) else { continue };
            let c = a.at(2).as_refs().into_iter().find_map(|rep| {
                let (_, ra) = self.type_and_args(rep).ok()?;
                ra.at(3).as_refs().into_iter().find_map(|si| self.colour_of_style(si, 0, &mut FxSet::default()))
            });
            if let Some(c) = c {
                mat.insert(mid, c);
            }
        }
        if mat.is_empty() {
            return;
        }
        // objects with a material of their own, whether it has a colour or not
        let mut own: FxSet<u64> = FxSet::default();
        for e in m.by_type("IFCRELASSOCIATESMATERIAL") {
            let Ok(a) = e.args() else { continue };
            let Some(rm) = a.opt_reference(5) else { continue };
            let ids = crate::common::material_ids(m, rm);
            let colour = ids.iter().find_map(|i| mat.get(i));
            for o in a.at(4).as_refs() {
                own.insert(o);
                if let Some(c) = colour {
                    self.product_colors.entry(o).or_insert(*c);
                }
            }
        }
        // the others have the material of their type
        let rel = attr::DEFINES_BY_TYPE;
        for e in m.by_type(rel.ty) {
            let Ok(a) = e.args() else { continue };
            let Some(c) = a.opt_reference(rel.parent).and_then(|t| self.product_colors.get(&t)).copied() else { continue };
            for o in a.at(rel.children).as_refs().into_iter().filter(|o| !own.contains(o)) {
                self.product_colors.entry(o).or_insert(c);
            }
        }
    }
}
