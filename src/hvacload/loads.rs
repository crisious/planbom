use super::*;
use crate::{
    engineering::{Inputs, USES},
    model::{p2, Element, WallType},
};

impl RoomUsageKind {
    pub fn key(self) -> &'static str {
        match self {
            Self::Office => "office",
            Self::Meeting => "meeting",
            Self::Lobby => "lobby",
            Self::Cleanroom => "cleanroom",
            Self::DataCenter => "datacenter",
            Self::Mechanical => "mechanical",
            Self::HospitalWard => "hospitalward",
            Self::Restroom => "restroom",
        }
    }
}
fn words(name: &str) -> Vec<String> {
    name.to_ascii_lowercase()
        .split(|c: char| !c.is_ascii_alphabetic())
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
        .collect()
}
pub fn infer_room_usage_known(name: &str) -> Option<RoomUsageKind> {
    use RoomUsageKind::*;
    let parts = words(name);
    let has = |korean: &[&str], english: &[&str]| {
        korean.iter().any(|k| name.contains(k)) || parts.iter().any(|p| english.contains(&p.as_str()))
    };
    if has(
        &["화장실", "변소", "욕실", "위생실"],
        &["restroom", "toilet", "wc", "bath", "bathroom"],
    ) || parts.windows(2).any(|s| s == ["rest", "room"])
    {
        return Some(Restroom);
    }
    if has(
        &["식당", "주방", "탕비", "창고", "계단", "주차장"],
        &["restaurant", "kitchen", "pantry", "storage", "stairs", "parking"],
    ) {
        return None;
    }
    if has(&["회의"], &["meeting", "conference", "conf"]) {
        Some(Meeting)
    } else if has(
        &["서버", "전산", "통신", "데이터센터"],
        &["data", "datacenter", "idc", "server"],
    ) {
        Some(DataCenter)
    } else if has(&["클린", "청정"], &["clean", "cleanroom"]) {
        Some(Cleanroom)
    } else if has(&["병동", "병실", "병원", "입원"], &["ward", "hospital", "hospitalward"]) {
        Some(HospitalWard)
    } else if has(&["기계", "공조", "펌프"], &["mechanical", "mech", "ahu"]) {
        Some(Mechanical)
    } else if has(&["로비", "복도", "홀"], &["lobby", "corridor", "hall"]) {
        Some(Lobby)
    } else if has(&["사무", "오피스", "업무"], &["office"]) {
        Some(Office)
    } else {
        None
    }
}

pub fn room_usage(e: &Element, name: &str) -> (RoomUsageKind, &'static str) {
    if let Some(v) = crate::engineering::tag(&e.kind, &e.note, "USE") {
        if let Some(&u) = USES.iter().find(|u| u.key().eq_ignore_ascii_case(v)) {
            return (u, "USE");
        }
    }
    infer_room_usage_known(name).map_or((RoomUsageKind::Office, "용도 모름, 오피스로 계산"), |u| (u, "실명"))
}

/// Name-only exclusions need site confirmation (NFTC 103 2.12.1).
pub fn sprinkler_excluded(e:&Element,name:&str)->bool{
    room_usage(e,name).0==RoomUsageKind::Restroom || ["계단실","승강로","파이프덕트","전기실","통신실","펌프실"].iter().any(|k|name.contains(k))
       || words(name).iter().any(|k|matches!(k.as_str(),"stairwell"|"stairs"|"shaft"|"electrical"|"telecom"|"pump"))
}
pub fn sanitary_use(e: &Element, name: &str) -> (bool, bool) {
    let (u, basis) = room_usage(e, name);
    let kitchen = basis != "USE"
        && (["주방", "싱크", "탕비"].iter().any(|k| name.contains(k))
            || words(name).iter().any(|p| matches!(p.as_str(), "kitchen" | "pantry")));
    (u == RoomUsageKind::Restroom, kitchen)
}
pub const LOAD_BASIS_NOTE:&str="간이 부하 계산. 미입력 용도별 W/m2는 가정값. 일사는 용도별 밀도에 포함한 것으로 봄. 바닥 손실 제외. 외기량은 환기횟수의 20%를 가정하며 1인당 기준과 비교하지 않음. 장비 선정에는 별도 부하계산서 필요. 재실 인원, 기기별 발열, 방위, 실제 열관류율, 위생기구 요소, 장비 성능, 방화구획 미반영. 외벽이 없을 때 둘레 35%, 창이 없을 때 창 25% 가정. 급기 온도차 10 K, 급기는 실내 현열 기준과 환기량 중 큰 값, 외기 부하는 코일에만 반영. 천장 높이는 층고의 72% (2.4~6 m), 냉수 5 K, 온수 10 K, 대기압 101.325 kPa, 실내 상대습도 50% 가정.";

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LoadInputs {
    pub site: String,
    pub site_source: String,
    pub outdoor_c: f32,
    pub wet_bulb_c: f32,
    pub winter_c: f32,
    pub indoor_c: f32,
    pub indoor_heat_c: f32,
    pub delta_supply_k: f32,
    pub wall_u: f32,
    pub window_u: f32,
    pub roof_u: f32,
    pub oa_fraction: f32,
    pub sensible_w_m2: f32,
    pub latent_w_m2: f32,
    pub ach: f32,
    pub assumed: Vec<String>,
    pub humidity_difference: f32,
}
impl LoadInputs {
    pub fn for_room(options: &Inputs, usage: RoomUsageKind) -> Self {
        let (site, outdoor_c, wet_bulb_c, winter_c) = options.weather();
        let (sensible_w_m2, latent_w_m2, ach) = options.density(usage);
        // ASHRAE Fundamentals 2025, Ch 1, psychrometric wet bulb balance. Saturation
        // pressure approximated by Magnus (kPa), 50% indoor RH at 101.325 kPa.
        let humidity = |t: f32, rh: f32| {
            let pv = rh * 0.61094 * (17.625 * t / (243.04 + t)).exp();
            0.621945 * pv / (101.325 - pv)
        };
        let wo = ((2501. - 2.326 * wet_bulb_c) * humidity(wet_bulb_c, 1.) - 1.006 * (outdoor_c - wet_bulb_c))
            / (2501. + 1.86 * outdoor_c - 4.186 * wet_bulb_c);
        let mut assumed: Vec<String> = [
            "indoor_c",
            "indoor_heat_c",
            "delta_supply_k",
            "wall_u",
            "window_u",
            "roof_u",
            "oa_fraction",
            "humidity_difference",
        ]
        .into_iter()
        .map(String::from)
        .collect();
        for (k, f) in [("sensible", "sensible_w_m2"), ("latent", "latent_w_m2"), ("ach", "ach")] {
            if options.0.get("usage_loads").and_then(|v| v[usage.key()].get(k)).is_none() {
                assumed.push(f.into());
            }
        }
        Self {
            site: site.into(),
            site_source: if options.0.contains_key("site") {
                "직접 입력"
            } else {
                "가정"
            }
            .into(),
            outdoor_c,
            wet_bulb_c,
            winter_c,
            indoor_c: 26.,
            indoor_heat_c: 20.,
            delta_supply_k: 10.,
            wall_u: 0.24,
            window_u: 1.5,
            roof_u: 0.15,
            oa_fraction: 0.2,
            sensible_w_m2,
            latent_w_m2,
            ach,
            assumed,
            humidity_difference: (wo - humidity(26., 0.5)).max(0.),
        }
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Envelope {
    pub gross_wall_m2: f32,
    pub window_m2: f32,
    pub roof_m2: f32,
    pub assumptions: Vec<String>,
}
impl Envelope {
    pub fn planned(gross: f32) -> Self {
        Self {
            gross_wall_m2: gross,
            window_m2: gross * 0.25,
            roof_m2: 0.,
            assumptions: vec!["창 없음, 25% 가정".into()],
        }
    }
}
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RoomLoadResult {
    pub room_id: u64,
    pub level: usize,
    pub level_name: String,
    pub room_name: String,
    pub usage: RoomUsageKind,
    pub usage_source: String,
    pub usage_assumed_office: bool,
    pub area_m2: f32,
    pub ach: f32,
    pub envelope: Envelope,
    pub inputs: LoadInputs,
    pub envelope_w: f32,
    pub envelope_heat_w: f32,
    pub roof_heat_w: f32,
    pub outdoor_cmh: f32,
    pub ventilation_sensible_w: f32,
    pub ventilation_latent_w: f32,
    pub sensible_w: f32,
    pub latent_w: f32,
    pub total_cooling_w: f32,
    pub heating_w: f32,
    pub supply_cmh: f32,
    pub installed_cmh: f32,
    pub difference_cmh: f32,
    pub chilled_water_lpm: f32,
    pub heating_water_lpm: f32,
}

pub fn room_load_for_box(
    usage: RoomUsageKind,
    w_mm: f32,
    d_mm: f32,
    height_mm: f32,
    envelope: Envelope,
    inputs: LoadInputs,
) -> RoomLoadResult {
    let area_m2 = (w_mm.abs() / 1000.) * (d_mm.abs() / 1000.);
    let ua = (envelope.gross_wall_m2 - envelope.window_m2).max(0.) * inputs.wall_u + envelope.window_m2 * inputs.window_u;
    let summer = inputs.outdoor_c - inputs.indoor_c;
    let winter = inputs.indoor_heat_c - inputs.winter_c;
    let envelope_w = ua * summer;
    let envelope_heat_w = ua * winter;
    let roof_heat_w = envelope.roof_m2 * inputs.roof_u * winter;
    let ach = inputs.ach;
    let circulation = area_m2 * (height_mm * 0.00072).clamp(2.4, 6.) * ach;
    let outdoor_cmh = circulation * inputs.oa_fraction;
    let air_capacity = 1.2 * 1005. * outdoor_cmh / 3600.;
    let ventilation_sensible_w = air_capacity * summer;
    let ventilation_latent_w = 1.2 * 2501000. * outdoor_cmh / 3600. * inputs.humidity_difference;
    let room_sensible = area_m2 * inputs.sensible_w_m2 + envelope_w;
    let sensible_w = room_sensible + ventilation_sensible_w;
    let latent_w = area_m2 * inputs.latent_w_m2 + ventilation_latent_w;
    let total_cooling_w = sensible_w + latent_w;
    let heating_w = envelope_heat_w + roof_heat_w + air_capacity * winter;
    let supply_cmh = (room_sensible * 3600. / (1.2 * 1005. * inputs.delta_supply_k)).max(circulation);
    RoomLoadResult {
        room_id: 0,
        level: 0,
        level_name: String::new(),
        room_name: usage.label().to_owned(),
        usage,
        usage_source: "계획".into(),
        usage_assumed_office: false,
        area_m2,
        ach,
        envelope,
        inputs,
        envelope_w,
        envelope_heat_w,
        roof_heat_w,
        outdoor_cmh,
        ventilation_sensible_w,
        ventilation_latent_w,
        sensible_w,
        latent_w,
        total_cooling_w,
        heating_w,
        supply_cmh,
        installed_cmh: 0.,
        difference_cmh: -supply_cmh,
        chilled_water_lpm: total_cooling_w * 0.001 * 14.33 / 5.,
        heating_water_lpm: heating_w * 0.001 * 14.33 / 10.,
    }
}

#[derive(Default)]
struct LevelGeometry<'a> {
    walls: Vec<&'a Element>,
    windows: HashMap<u64, Vec<(f32, f32, f32)>>,
    air: Vec<(u64, P2, f32)>,
}
impl LevelGeometry<'_> {
    fn room_envelope(&self, lo: P2, hi: P2, h: f32, roof: bool) -> Envelope {
        let mut x = Envelope::default();
        if roof {
            x.roof_m2 = (hi.x - lo.x) * (hi.y - lo.y) * 1e-6;
        }
        let mut glazed = false;
        for e in &self.walls {
            let Kind::Wall { a, b, h, .. } = e.kind else { continue };
            let windows = self.windows.get(&e.id);
            glazed |= windows.is_some();
            let (a, b, start, end) = if (a.y - b.y).abs() < 0.01 && ((lo.y - a.y).abs() <= 250. || (hi.y - a.y).abs() <= 250.) {
                (a.x, b.x, lo.x, hi.x)
            } else if (a.x - b.x).abs() < 0.01 && ((lo.x - a.x).abs() <= 250. || (hi.x - a.x).abs() <= 250.) {
                (a.y, b.y, lo.y, hi.y)
            } else {
                continue;
            };
            let left = start.max(a.min(b));
            let right = end.min(a.max(b));
            if right <= left {
                continue;
            }
            x.gross_wall_m2 += (right - left) * h * 1e-6;
            for &(d, w, wh) in windows.into_iter().flatten() {
                let center = a + (b - a).signum() * d;
                x.window_m2 += ((center + w / 2.).min(right) - (center - w / 2.).max(left)).max(0.) * wh.min(h) * 1e-6;
            }
        }
        if self.walls.is_empty() {
            x.gross_wall_m2 = 2. * ((hi.x - lo.x) + (hi.y - lo.y)) * 0.35 * h * 1e-6;
            x.assumptions.push("외벽 없음, 둘레 35% 가정".into());
        }
        if !glazed && x.gross_wall_m2 > 0. {
            x.window_m2 = x.gross_wall_m2 * 0.25;
            x.assumptions.push("창 없음, 25% 가정".into());
        }
        if x.window_m2 > x.gross_wall_m2 {
            x.assumptions.push("창 면적이 외벽 초과, 확인 필요".into());
        }
        x
    }
}
pub(crate) fn room_contains(a:P2,b:P2,p:P2)->bool {
    p.x>=a.x.min(b.x) && p.x<=a.x.max(b.x) && p.y>=a.y.min(b.y) && p.y<=a.y.max(b.y)
}

pub fn room_airflow_rows(proj: &Project) -> Vec<RoomLoadResult> {
    let mut by_level: HashMap<usize, LevelGeometry> = HashMap::new();
    for e in &proj.elements {
        let g = by_level.entry(e.level).or_default();
        match e.kind {
            Kind::Wall {
                wt: WallType::Ext300, ..
            } => g.walls.push(e),
            Kind::Window { host, d, w, h, .. } => g.windows.entry(host).or_default().push((d, w, h)),
            Kind::Terminal {
                sys: DuctSys::Supply,
                p,
                flow,
                ..
            } if flow > 0. => g.air.push((e.id, p, flow)),
            _ => (),
        }
    }
    let default = Inputs::default();
    let max_elev = proj.levels.iter().map(|l| l.elev).fold(f32::NEG_INFINITY, f32::max);
    let mut used = std::collections::HashSet::new();
    let mut rooms = proj
        .elements
        .iter()
        .filter(|e| matches!(e.kind, Kind::Room { .. }))
        .collect::<Vec<_>>();
    rooms.sort_by_key(|e| e.id);
    rooms
        .into_iter()
        .filter_map(|e| {
            let Kind::Room { a, b, name, .. } = &e.kind else { return None };
            let (lo, hi) = (p2(a.x.min(b.x), a.y.min(b.y)), p2(a.x.max(b.x), a.y.max(b.y)));
            let level = proj.levels.get(e.level);
            let h = level.map_or(4000., |l| l.height);
            let (u, source) = room_usage(e, name);
            let options = proj.run_table.row(e.level).map_or(&default, |r| &r.engineering);
            let g = &by_level[&e.level];
            let envelope = g.room_envelope(lo, hi, h, level.is_some_and(|l| l.elev == max_elev));
            let mut r = room_load_for_box(u, hi.x - lo.x, hi.y - lo.y, h, envelope, LoadInputs::for_room(options, u));
            r.room_id = e.id;
            r.room_name = if name.trim().is_empty(){format!("실-{}",e.id)}else{name.clone()};
            r.level = e.level;
            r.level_name = proj.level_name(e.level);
            r.usage_source = source.into();
            r.usage_assumed_office = source.starts_with("용도 모름");
            for &(id, p, q) in &g.air {
                if room_contains(lo,hi,p) && used.insert(id) {
                    r.installed_cmh += q;
                }
            }
            r.difference_cmh = r.installed_cmh - r.supply_cmh;
            Some(r)
        })
        .collect()
}
pub use room_airflow_rows as compute_room_loads;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HvacLoadSummary {
    pub rooms: Vec<RoomLoadResult>,
    pub levels_without_rooms: Vec<String>,
    pub office_assumed_rooms: usize,
    pub total_area_m2: f32,
    pub total_sensible_kw: f32,
    pub total_latent_kw: f32,
    pub total_cooling_kw: f32,
    pub total_heating_kw: f32,
    pub total_supply_cmh: f32,
    pub total_installed_cmh: f32,
    pub total_chw_lpm: f32,
    pub total_hw_lpm: f32,
    #[serde(default)]
    pub basis:Vec<String>,
    pub basis_note: String,
}
impl HvacLoadSummary {
    pub fn assumption_note(&self) -> String {
        let mut notes = Vec::new();
        if self.rooms.is_empty() {
            notes.push("해당 없음".to_owned())
        }
        let unknown = self
            .rooms
            .iter()
            .filter(|r| r.usage_assumed_office)
            .map(|r| r.room_name.as_str())
            .collect::<Vec<_>>();
        if !unknown.is_empty() {
            notes.push(format!(
                "용도 모름, 오피스로 계산 {}개 ({})",
                unknown.len(),
                unknown.join(", ")
            ))
        }
        for name in &self.levels_without_rooms {
            notes.push(format!("{name} 실 없음, 부하 계산 안 함"))
        }
        notes.join(" / ")
    }
    pub fn summary(&self) -> String {
        let mut s = self.assumption_note();
        if !self.rooms.is_empty() {
            s=format!("냉방 {:.1} kW, 난방 {:.1} kW, 냉수 {:.1} LPM, 온수 {:.1} LPM, 필요 {:.1} CMH, 설치 {:.1} CMH (실별 합계), 오피스로 가정 {}개. {s}",self.total_cooling_kw,self.total_heating_kw,self.total_chw_lpm,self.total_hw_lpm,self.total_supply_cmh,self.total_installed_cmh,self.office_assumed_rooms);
        }
        s
    }
    pub fn markdown(&self) -> String {
        use crate::brief::md_cell;
        let mut md = format!("- Total Cooling Load / 실별 부하. {}\n\n", md_cell(&self.summary()));
        if !self.rooms.is_empty() {
            md.push_str("|층|실|용도|출처|필요 CMH|설치 CMH|차이 CMH|외기 CMH|외벽 총면적/창 m2|계산 근거|\n|---|---|---|---|---:|---:|---:|---:|---|---|\n");
            for r in &self.rooms {
                let cond = if r.usage == RoomUsageKind::Mechanical {
                    " (급기 판정 제외)"
                } else {
                    ""
                };
                let i = &r.inputs;
                md.push_str(&format!("|{}|{}|{}{}|{}|{:.1}|{:.1}|{:+.1}|{:.1}|{:.2}/{:.2}|{} {} ({:.1}/{:.1}/{:.1} C), {:.2}/{:.2} W/m2, {:.2} 회/h. {}|\n",md_cell(&r.level_name),md_cell(&r.room_name),r.usage.label(),cond,r.usage_source,r.supply_cmh,r.installed_cmh,r.difference_cmh,r.outdoor_cmh,r.envelope.gross_wall_m2,r.envelope.window_m2,i.site,i.site_source,i.outdoor_c,i.wet_bulb_c,i.winter_c,i.sensible_w_m2,i.latent_w_m2,i.ach,r.envelope.assumptions.join(", ")));
            }
        }
        md.push_str(&format!("\n계산 근거. {} 외기 국토교통부고시 제2026-360호 별표7, 실내 냉방 26 C 및 난방 20 C 가정(별표8 사무소 범위, 병실 등 용도별 재검토). 외벽/창/지붕은 별표1 중부2 공동주택 외 직접 외기의 0.24/1.5/0.15 W/m2K 가정. 다른 지역도 같은 단열 가정. {}\n\n",self.basis_note,crate::mepdim::BASIS));
        md
    }
    pub fn as_json(&self) -> serde_json::Value {
        let mut v = serde_json::json!(self);
        if self.rooms.is_empty() {
            for (k, x) in v.as_object_mut().unwrap() {
                if k.starts_with("total_") {
                    *x = serde_json::Value::Null;
                }
            }
        }
        v["summary"] = serde_json::json!(self.summary());
        v
    }
}
/// Aggregate room loads into a project-level HVAC load summary.
pub fn summarize_hvac_loads(proj: &Project) -> HvacLoadSummary {
    let rooms = compute_room_loads(proj);
    let mut total_area_m2 = 0.0_f32;
    let mut total_sensible_w = 0.0_f32;
    let mut total_latent_w = 0.0_f32;
    let mut total_cooling_w = 0.0_f32;
    let mut total_heating_w = 0.0_f32;
    let mut total_supply_cmh = 0.0_f32;
    let mut total_chw_lpm = 0.0_f32;
    let mut total_hw_lpm = 0.0_f32;

    for r in &rooms {
        total_area_m2 += r.area_m2;
        total_sensible_w += r.sensible_w;
        total_latent_w += r.latent_w;
        total_cooling_w += r.total_cooling_w;
        total_heating_w += r.heating_w;
        total_supply_cmh += r.supply_cmh;
        total_chw_lpm += r.chilled_water_lpm;
        total_hw_lpm += r.heating_water_lpm;
    }

    HvacLoadSummary {
        office_assumed_rooms: rooms.iter().filter(|r| r.usage_assumed_office).count(),
        levels_without_rooms: (0..proj.levels.len())
            .filter(|&l| !rooms.iter().any(|r| r.level == l))
            .map(|l| proj.level_name(l))
            .collect(),
        total_installed_cmh: rooms.iter().map(|r| r.installed_cmh).sum::<f32>() + 0.,
        basis:vec![LOAD_BASIS_NOTE.into()],
        basis_note: LOAD_BASIS_NOTE.into(),
        rooms,
        total_area_m2,
        total_sensible_kw: total_sensible_w / 1000.0,
        total_latent_kw: total_latent_w / 1000.0,
        total_cooling_kw: total_cooling_w / 1000.0,
        total_heating_kw: total_heating_w / 1000.0,
        total_supply_cmh,
        total_chw_lpm,
        total_hw_lpm,
    }
}

// ---------------------------------------------------------------------------
