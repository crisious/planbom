//! Optional engineering inputs. One schema drives validation, the studio and MCP.
use crate::{hvacload::RoomUsageKind, model::Kind};
use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};

// 국토교통부고시 제2026-360호 별표7. Design DB/WB and heating DB (degrees C).
pub const WEATHER: [(&str, f32, f32, f32); 17] = [
    ("서울", 31.2, 25.5, -11.3),
    ("인천", 30.1, 25., -10.4),
    ("수원", 31.2, 25.5, -12.4),
    ("춘천", 31.6, 25.2, -14.7),
    ("강릉", 31.6, 25.1, -7.9),
    ("대전", 32.3, 25.5, -10.3),
    ("청주", 32.5, 25.8, -12.1),
    ("전주", 32.4, 25.8, -8.7),
    ("서산", 31.1, 25.8, -9.6),
    ("광주", 31.8, 26., -6.6),
    ("대구", 33.3, 25.8, -7.6),
    ("부산", 30.7, 26.2, -5.3),
    ("진주", 31.6, 26.3, -8.4),
    ("울산", 32.2, 26.8, -7.),
    ("포항", 32.5, 26., -6.4),
    ("목포", 31.1, 26.3, -4.7),
    ("제주", 30.9, 26.3, 0.1),
];
pub const USES: [RoomUsageKind; 8] = {
    use RoomUsageKind::*;
    [
        Office,
        Meeting,
        Lobby,
        Cleanroom,
        DataCenter,
        Mechanical,
        HospitalWard,
        Restroom,
    ]
};

pub const KEYS: [&str; 14] = [
    "site",
    "fire_occupancy",
    "fire_resistant",
    "supply_mode",
    "demand_factors",
    "usage_loads",
    "incomer_length_m",
    "transformer_kva",
    "transformer_z_pct",
    "seismic_nonfire",
    "room_limits",
    "fire_insulation",
    "alarm_loss_mpa",
    "fire_finish_noncombustible",
];
fn number(min: f64, max: f64, unit: &str) -> Value {
    json!({"type":"number","minimum":min,"maximum":max,"description":unit})
}
fn object(props: Value) -> Value {
    json!({"type":"object","properties":props,"additionalProperties":false,"minProperties":1})
}
pub fn schema(key: &str) -> Value {
    match key {
 "site"=>json!({"type":"string","enum":WEATHER.map(|r|r.0),"description":"설계 외기 지역"}),
 "fire_occupancy"=>json!({"type":"string","enum":["other","factory","special_factory","retail","neighbourhood","transport","mixed","mixed_retail","underground"]}),
 "alarm_loss_mpa"=>number(0.,10.,"유수검지장치 제조사 손실 MPa (설계유량에서)"),
 "fire_insulation"=>json!({"type":"boolean","description":"소화관 동파 방지 보온 별도 선택"}),
 "fire_finish_noncombustible"=>json!({"type":"boolean","description":"벽과 반자의 실내 마감 모두 불연"}),
 "fire_resistant"=>json!({"type":"boolean","description":"내화구조 확인, 일반 장소 수평거리 2300 mm"}),
 "seismic_nonfire"=>json!({"type":"boolean","description":"비소방 내진 지지 선택, 건축주 협의 대상, 예시 단가"}),
 "supply_mode"=>json!({"type":"string","enum":["lv","hv"]}),
 "demand_factors"=>object(json!({"lighting":number(0.,1.,"수용률"),"outlets":number(0.,1.,"수용률"),"power":number(0.,1.,"수용률"),"ambient_c":number(10.,80.,"C"),"outlet_w":number(0.,1000000.,"W")})),
 "usage_loads"=>object(Value::Object(USES.iter().map(|u|(u.key().into(),object(json!({"sensible":number(0.,10000.,"W/m2"),"latent":number(0.,10000.,"W/m2"),"ach":number(0.,200.,"1/h")})))).collect())),
 "room_limits"=>object(json!({
    "mech_width_mm":number(4000.,200000.,"mm"),
    "min_area_m2":number(0.,40000.,"m2"),
    "min_clear_area_m2":number(0.,40000.,"m2 (벽·기둥 공제 후)"),
    "area_by_room_m2":{"type":"object","minProperties":1,"propertyNames":{"minLength":1,"maxLength":120},
        "description":"층별 일반실 이름별 최소 면적 (m2). 지정한 실은 반드시 유지합니다.",
        "additionalProperties":number(0.,40000.,"m2")},
    "min_width_mm":number(2500.,200000.,"mm"),
    "min_depth_mm":number(2500.,200000.,"mm"),
    "min_rooms":json!({"type":"integer","minimum":1,"maximum":1000})
 })),
 "incomer_length_m"=>number(0.001,100000.,"m"),
 "transformer_kva"=>number(0.001,1000000.,"kVA"),
 "transformer_z_pct"=>number(0.001,100.,"%"),
 _=>Value::Null,
 }
}

fn validate(path: &str, v: &Value, rule: &Value, errors: &mut Vec<String>) {
    let ok = match rule["type"].as_str() {
        Some("string") => rule["enum"].as_array().is_some_and(|items| items.contains(v)),
        Some("boolean") => v.is_boolean(),
        Some("integer") => v.as_f64().is_some_and(|n|n.fract()==0. && (1.0..=1000.).contains(&n)),
        Some("number") => v
            .as_f64()
            .is_some_and(|n| n >= rule["minimum"].as_f64().unwrap() && n <= rule["maximum"].as_f64().unwrap()),
        Some("object") => {
            if let Some(o) = v.as_object() {
                for (k, x) in o {
                    let sub = if rule["additionalProperties"].is_object() {
                        if k.trim().is_empty() || k.chars().count()>120 || k.chars().any(char::is_control) {
                            errors.push(format!("{path} 실 이름 확인 필요"));
                        }
                        &rule["additionalProperties"]
                    } else { &rule["properties"][k] };
                    validate(&format!("{path}.{k}"), x, sub, errors);
                }
                !o.is_empty()
            } else {
                false
            }
        }
        _ => false,
    };
    if !ok {
        let expected = match rule["type"].as_str() {
            Some("integer") => "1~1000 정수".into(),
            Some("number") => format!("{}~{} {}", rule["minimum"], rule["maximum"], rule["description"]),
            Some("string") => rule["enum"].to_string(),
            Some("boolean") => "true / false".into(),
            Some("object") => "한 항목 이상을 가진 객체".into(),
            _ => "모르는 키".into(),
        };
        errors.push(format!("'{path}' 값 {v} 확인 필요 ({expected})"))
    }
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct Inputs(pub Map<String, Value>);
impl Inputs {
    pub fn check(&self, errors: &mut Vec<String>) {
        for (key, v) in &self.0 {
            validate(key, v, &schema(key), errors)
        }
    }
    pub fn weather(&self) -> (&'static str, f32, f32, f32) {
        let site = self.0.get("site").and_then(Value::as_str);
        WEATHER.into_iter().find(|r| Some(r.0) == site).unwrap_or(WEATHER[0])
    }
    pub fn density(&self, u: RoomUsageKind) -> (f32, f32, f32) {
        let (s, l, a) = u.base_params();
        let Some(o) = self.0.get("usage_loads").and_then(|v| v.get(u.key())) else {
            return (s, l, a);
        };
        let v = |k: &str, d| o[k].as_f64().map_or(d, |x| x as f32);
        (v("sensible", s), v("latent", l), v("ach", a))
    }
    pub fn rows(&self, clean: bool) -> Vec<(&'static str, String, &'static str)> {
        KEYS.into_iter()
            .map(|k| {
                let default = match k {
                    "site" => "서울",
                    "room_limits" => "기계실 자동, 일반실 최소 한 변 2500 mm",
                    "fire_occupancy" if clean => "factory",
                    "fire_occupancy" => "other",
                    "fire_resistant" | "seismic_nonfire" | "fire_insulation" => "false",
                    "supply_mode" => "lv",
                    "demand_factors" => "조명 0.70, 콘센트 0.50, 동력 0.80, 주위 40 C, 콘센트 2400 W/면",
                    "usage_loads" => "용도별 발열과 환기횟수 기본값",
                    _ => "미입력",
                };
                let source = if matches!(k, "alarm_loss_mpa" | "fire_finish_noncombustible" | "incomer_length_m" | "transformer_kva" | "transformer_z_pct") {
                    "없음"
                } else {
                    "가정"
                };
                match self.0.get(k) {
                    Some(v) => (
                        k,
                        v.as_str().map_or_else(|| v.to_string(), String::from),
                        if v.is_object() {
                            "입력 항목 외 가정"
                        } else {
                            "직접 입력"
                        },
                    ),
                    None => (k, default.to_owned(), source),
                }
            })
            .collect()
    }
}

// JSON keys are optional at every depth. Removing a check restores the assumption,
// never a synthetic explicit value. Structured controls cannot insert an invalid key.
fn field(ui: &mut eframe::egui::Ui, k: &str, rule: &Value, prev: Option<&Value>, default: &Value) -> Option<Value> {
    use eframe::egui::{ComboBox, DragValue};
    if rule["additionalProperties"].is_object() {
        let mut result = prev.and_then(Value::as_object).cloned().unwrap_or_default();
        ui.collapsing("일반실별 최소 면적 (m2)", |ui| {
            let id = ui.make_persistent_id(k);
            let mut name = ui.data_mut(|d| d.get_temp::<String>(id)).unwrap_or_default();
            ui.horizontal(|ui| {
                ui.label("실 이름");
                ui.text_edit_singleline(&mut name);
                if ui.add_enabled(!name.trim().is_empty(), eframe::egui::Button::new("추가")).clicked() {
                    result.entry(name.trim()).or_insert(json!(6.25));
                    name.clear();
                }
            });
            ui.data_mut(|d| d.insert_temp(id, name));
            result.retain(|key, v| ui.push_id(key, |ui| {
                if let Some(number) = field(ui, key, &rule["additionalProperties"], Some(v), &Value::Null) {
                    *v = number;
                    true
                } else { false }
            }).inner);
        });
        return (!result.is_empty()).then_some(Value::Object(result));
    }
    if let Some(children) = rule["properties"].as_object() {
        let mut result = prev.and_then(Value::as_object).cloned().unwrap_or_default();
        ui.collapsing(k, |ui| {
            for (child, sub) in children {
                ui.push_id(child, |ui| {
                    if let Some(v) = field(ui, child, sub, result.get(child), &default[child]) {
                        result.insert(child.clone(), v);
                    } else {
                        result.remove(child);
                    }
                });
            }
        });
        return (!result.is_empty()).then_some(Value::Object(result));
    }
    ui.horizontal(|ui| {
        let mut enabled = prev.is_some();
        ui.checkbox(&mut enabled, k);
        if !enabled {
            ui.label(if default.is_null() { "미입력" } else { "가정" });
            return None;
        }
        let old = prev.unwrap_or(default);
        if let Some(items) = rule["enum"].as_array() {
            let mut v = if items.contains(old) { old.clone() } else { items[0].clone() };
            ComboBox::from_id_salt(k)
                .selected_text(v.as_str().unwrap_or(""))
                .show_ui(ui, |ui| {
                    for opt in items {
                        ui.selectable_value(&mut v, opt.clone(), opt.as_str().unwrap_or(""));
                    }
                });
            Some(v)
        } else if rule["type"] == "boolean" {
            let mut b = old.as_bool().unwrap_or(false);
            ui.checkbox(&mut b, "적용");
            Some(json!(b))
        } else {
            let mut n = old.as_f64().unwrap_or(1.);
            ui.add(
                DragValue::new(&mut n)
                    .speed(0.1)
                    .range(rule["minimum"].as_f64().unwrap()..=rule["maximum"].as_f64().unwrap()),
            );
            ui.label(rule["description"].as_str().unwrap_or(""));
            if rule["type"]=="integer"{Some(json!(n.round() as u64))}else{Some(json!(n))}
        }
    })
    .inner
}
pub fn controls(ui: &mut eframe::egui::Ui, rb: &mut crate::brief::ResolvedBrief) {
    ui.collapsing("설비 계산 입력",|ui|{
 ui.label("선택하지 않은 값은 가정 또는 미입력입니다. 소화관 보온과 비소방 내진 지지는 선택 시에만 예시 단가로 반영합니다. 급수압은 기준개수 x 80 L/min이 흐를 때의 수원 압력입니다.");
 let defaults=json!({"room_limits":{"mech_width_mm":4000.,"min_width_mm":2500.,"min_depth_mm":2500.,"min_area_m2":6.25,"min_rooms":1},"site":"서울","supply_mode":"lv","fire_occupancy":if rb.brief.room_usage==crate::floorplan::RoomUsage::Cleanroom{"factory"}else{"other"},"fire_resistant":false,"seismic_nonfire":false,"fire_insulation":false,"alarm_loss_mpa":0.,"fire_finish_noncombustible":false,"demand_factors":{"lighting":0.70,"outlets":0.50,"power":0.80,"ambient_c":40.,"outlet_w":2400.},"usage_loads":Value::Object(USES.iter().map(|u|{let(s,l,a)=u.base_params();(u.key().to_owned(),json!({"sensible":s,"latent":l,"ach":a}))}).collect())});
 for k in KEYS {ui.push_id(k,|ui|{
 let map=&mut rb.brief.engineering.0;
 let value=field(ui,k,&schema(k),map.get(k),&defaults[k]);
 if map.get(k)!=value.as_ref(){rb.sentence=None;if let Some(v)=value{map.insert(k.into(),v);rb.explicit.insert(k.into());}else{map.remove(k);rb.explicit.remove(k);}}
 });}
 });
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Target {
    Equipment,
    Light,
    Electrical,
    Room,
    Wall,
    Panel,
}
use Target::*;
const TAGS: &[(&str, Target, &[&str])] = &[
    ("KW", Equipment, &["", "KW"]),
    ("V", Equipment, &["", "V"]),
    ("PH", Equipment, &[""]),
    ("PF", Equipment, &[""]),
    ("W", Light, &["", "W"]),
    ("EM", Electrical, &[""]),
    ("ROLE", Panel, &[]),
    ("USE", Room, &[]),
    ("WC", Room, &[""]),
    ("UR", Room, &[""]),
    ("LAV", Room, &[""]),
    ("SK", Room, &[""]),
    ("SH", Room, &[""]),
    ("FV", Room, &[""]),
    ("FIRE_WALL", Wall, &[""]),
];
pub fn units(k: &str) -> Option<&'static [&'static str]> {
    TAGS.iter().find(|r| r.0 == k).map(|r| r.2)
}
pub fn tag<'a>(kind: &Kind, note: &'a str, key: &str) -> Option<&'a str> {
    let (_, target, units) = TAGS.iter().find(|r| r.0 == key)?;
    if !matches!(
        (target, kind),
        (Equipment | Electrical, Kind::Equip { .. })
            | (Light | Electrical, Kind::Light { .. })
            | (Room, Kind::Room { .. })
            | (Wall, Kind::Wall { .. })
            | (Panel, Kind::Panel { .. })
    ) {
        return None;
    }
    let mut tags = note
        .split_whitespace()
        .filter_map(|t| t.split_once('='))
        .filter(|t| t.0 == key);
    let value = tags.next()?.1;
    if tags.next().is_some() {
        return None;
    }
    let ok = if units.is_empty() {
        match key {
            "ROLE" => value == "MDB",
            "USE" => USES.iter().any(|u| u.key().eq_ignore_ascii_case(value)),
            _ => false,
        }
    } else {
        let (x, _) = crate::mepeng::note_val_unit(note, key)?;
        match key {
            "PH" => x == 1. || x == 3.,
            "PF" => x > 0. && x <= 1.,
            "EM" | "FV" | "FIRE_WALL" => x == 0. || x == 1.,
            "WC" | "UR" | "LAV" | "SK" | "SH" => x.fract() == 0. && (0.0..=100000.).contains(&x),
            _ => x > 0.,
        }
    };
    ok.then_some(value)
}
pub fn input<'a>(p: &'a crate::model::Project, level: usize, key: &str) -> Option<&'a Value> {
    p.run_table
        .rows
        .iter()
        .find(|r| r.level == level)?
        .engineering
        .0
        .get(key)
}
pub fn enabled(p: &crate::model::Project, level: usize, key: &str) -> bool {
    input(p, level, key).and_then(Value::as_bool) == Some(true)
}
