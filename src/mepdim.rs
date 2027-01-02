//! Pipe dimensions in mm. Nominal size is never an inside diameter.
use crate::{mepeng::PipeMaterial, model::PipeSys};

#[derive(Debug, Clone, Copy)]
pub struct PipeDim {
    pub od: f32,
    pub wall: f32,
    pub kg_m: f32,
}
impl PipeDim {
    pub fn bore(self) -> f32 {
        self.od - 2. * self.wall
    }
}

// KS D 3507 원문 대조 전. Carbon steel, OD and wall thickness (mm).
const STEEL: &[(u16, f32, f32)] = &[
    (15, 21.7, 2.65),
    (20, 27.2, 2.65),
    (25, 34., 3.25),
    (32, 42.7, 3.25),
    (40, 48.6, 3.25),
    (50, 60.5, 3.65),
    (65, 76.3, 3.65),
    (80, 89.1, 4.05),
    (90, 101.6, 4.05),
    (100, 114.3, 4.5),
    (125, 139.8, 4.85),
    (150, 165.2, 4.85),
    (200, 216.3, 5.85),
    (250, 267.4, 6.4),
    (300, 318.5, 7.),
];
// JIS G 3448 Su, manufacturer's SUS304 values, KS D 3595 원문 대조 전.
const SU: &[(u16, f32, f32, f32)] = &[
    (20, 22.22, 1., 0.529),
    (25, 28.58, 1., 0.687),
    (30, 34., 1.2, 0.980),
    (40, 42.7, 1.2, 1.24),
    (50, 48.6, 1.2, 1.42),
    (60, 60.5, 1.5, 2.2),
    (75, 76.3, 1.5, 2.79),
    (80, 89.1, 2., 4.34),
    (100, 114.3, 2., 5.59),
    (125, 139.8, 2., 6.87),
    (150, 165.2, 3., 12.1),
];
// VG2 PVC 출처 약함, 원문 대조 전. Last column is mass per FOUR metres.
const VG2: &[(u16, f32, f32, f32)] = &[
    (50, 60., 1.8, 2.084),
    (65, 76., 2.2, 3.300),
    (75, 89., 2.7, 4.636),
    (100, 114., 3.1, 6.948),
    (125, 140., 4.1, 10.956),
    (150, 165., 5.1, 15.764),
    (200, 216., 6.5, 26.288),
];
pub fn pipe_dim(material: PipeMaterial, dn: f32) -> Option<PipeDim> {
    use PipeMaterial::*;
    let (od, wall, kg_m) = match material {
        Steel => {
            let &(_, od, t) = STEEL.iter().find(|r| r.0 as f32 == dn)?;
            (od, t, 0.02466 * t * (od - t))
        }
        Copper => return None,
        Pvc | Stainless => {
            let &(_, od, t, m) = if material == Pvc { VG2 } else { SU }
                .iter()
                .find(|r| r.0 as f32 == dn)?;
            (od, t, if material == Pvc { m / 4. } else { m })
        }
    };
    Some(PipeDim { od, wall, kg_m })
}
pub fn material(sys: PipeSys) -> PipeMaterial {
    match sys {
        PipeSys::Sanitary => PipeMaterial::Pvc,
        PipeSys::ColdWater => PipeMaterial::Stainless,
        PipeSys::HotWater => PipeMaterial::Copper,
        _ => PipeMaterial::Steel,
    }
}
pub fn for_system(sys: PipeSys, dn: f32) -> Option<PipeDim> {
    pipe_dim(material(sys), dn)
}
/// Draw and test the original model width when OD is unknown. Never use this for quantities or hydraulics.
pub fn clearance(sys: PipeSys, dn: f32) -> f32 {
    for_system(sys, dn).map_or(dn, |d| d.od)
}
pub fn steel_width(dn: f32) -> f32 {
    clearance(PipeSys::Fire, dn)
}
pub const BASIS:&str="강관 KS D 3507, 저압 덕트 판 두께 원문 대조 전. 급수 JIS G 3448 Su 적용(국내 표 원문 대조 전), 배수 PVC VG2 출처 약함. 동관과 규격표에 없는 치수는 무게와 단면 계산 제외, 간섭은 모델 폭 사용.";

pub fn selected(p: &crate::model::Project, table: &crate::runtable::RunTable, l: usize, key: &str) -> bool {
    table
        .row(l)
        .or_else(|| p.run_table.row(l))
        .and_then(|r| r.engineering.0.get(key))
        .and_then(|v| v.as_bool())
        == Some(true)
}
pub struct SysProps {
    pub pipe: Option<PipeMaterial>,
    pub insulated: bool,
    pub painted: bool,
}
pub fn sys_props(class: crate::mepnet::RunClass, fire_insulation: bool) -> SysProps {
    use crate::mepnet::RunClass::*;
    let (pipe, insulated) = match class {
        Pipe(sys) => (
            Some(material(sys)),
            match sys {
                PipeSys::Sanitary => false,
                PipeSys::Fire => fire_insulation,
                _ => true,
            },
        ),
        Duct(sys) => (None, sys != crate::model::DuctSys::Exhaust),
        Tray(_) => (None, false),
    };
    SysProps {
        pipe,
        insulated,
        painted: pipe == Some(PipeMaterial::Steel),
    }
}
