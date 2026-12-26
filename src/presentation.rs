//! Presentation is per request. No mariner settings live in shared decoded cells.
use chrono::{Datelike, NaiveDate, Utc};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet};

macro_rules! choices {
    ($name:ident: $($variant:ident),+) => {
        #[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
        #[serde(rename_all="snake_case")]
        pub enum $name { $($variant),+ }
        impl $name {
            fn values() -> Value { json!([$(Self::$variant),+]) }
        }
    };
}
choices!(Display: Standard, All);
choices!(Units: Metres, Feet, Fathoms);
choices!(Points: Simplified, Paper);
choices!(Boundaries: Plain, Symbolized);
choices!(Text: None, Important, All, Custom);
choices!(ContourLabels: None, Safety, All);
choices!(WaterColoring: Consistent, PerCell);

impl Units {
    pub fn convert(self, metres: f64) -> f64 {
        metres
            / match self {
                Self::Metres => 1.,
                Self::Feet => 0.3048,
                Self::Fathoms => 1.8288,
            }
    }
}

pub const GROUPS: &[(&str, &str, bool)] = &[
    ("drying", "Drying line", true),
    ("aids", "Buoys, beacons and structures", true),
    ("lights", "Lights", true),
    ("boundaries", "Boundaries and limits", true),
    ("restrictions", "Prohibited and restricted areas", true),
    ("scale", "Chart scale boundaries", true),
    ("cautions", "Cautionary notes", true),
    ("routes", "Routeing systems and ferry routes", true),
    ("sea_lanes", "Archipelagic sea lanes", true),
    ("standard_other", "Other standard objects", true),
    ("soundings", "Spot soundings", false),
    ("cables", "Submarine cables and pipelines", false),
    ("dangers", "Details of isolated dangers", false),
    ("magnetic", "Magnetic variation", false),
    ("depth_contours", "Depth contours", false),
    ("seabed", "Seabed", false),
    ("tidal", "Tides and currents", false),
    ("other", "Other chart information", false),
];
pub const TEXT_GROUPS: &[(&str, &str)] = &[
    ("important", "Clearances, bearings and route information"),
    ("aids", "Names and numbers of navigation aids"),
    ("lights", "Light descriptions"),
    ("notes", "Chart notes"),
    ("seabed", "Nature of seabed"),
    ("names", "Geographic names"),
    ("magnetic", "Magnetic variation and swept depths"),
    ("heights", "Heights on land"),
    ("berths", "Berth numbers"),
    ("currents", "Current velocity"),
    ("other", "Other labels"),
];

pub type Codes = BTreeSet<String>;

// Declare wire names, types, defaults and discovery metadata together.
macro_rules! settings {
    ($($key:ident: $ty:ty = $val:expr, $section:literal, $label:literal, $kind:expr;)+) => {
        #[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
        #[serde(default,deny_unknown_fields)]
        pub struct DisplaySettings {$(pub $key:$ty,)+}
        impl Default for DisplaySettings {
            fn default()->Self{Self{$($key:$val,)+}}
        }
        fn fields()->Vec<Value> {
            vec![$(json!({"key":stringify!($key),"section":$section,"label":$label,"type":$kind}),)+]
        }
    }
}
settings! {
    display:Display=Display::Standard,"Objects","Chart detail",Display::values();
    depth_units:Units=Units::Metres,"Depths","Depth units",Units::values();
    safety_contour:f64=30.,"Depths","Safety contour","depth";
    safety_depth:f64=30.,"Depths","Safety depth","depth";
    water_coloring:WaterColoring=WaterColoring::Consistent,"Depths","Water coloring",WaterColoring::values();
    depth_shades:u8=2,"Depths","Water shades",[2,4];
    shallow_contour:f64=2.,"Depths","Shallow contour","depth";
    deep_contour:f64=30.,"Depths","Deep contour","depth";
    shallow_pattern:bool=false,"Depths","Pattern on shallow water","boolean";
    contour_labels:ContourLabels=ContourLabels::None,"Depths","Contour labels",ContourLabels::values();
    shallow_dangers:bool=false,"Depths","Isolated dangers in shallow water","boolean";
    show_groups:Codes=Codes::new(),"Objects","Show groups","list";
    hide_groups:Codes=Codes::new(),"Objects","Hide groups","list";
    show_classes:Codes=Codes::new(),"Objects","Show classes","list";
    hide_classes:Codes=Codes::new(),"Objects","Hide classes","list";
    text:Text=Text::None,"Text","Labels",Text::values();
    text_groups:Codes=Codes::new(),"Text","Label groups","list";
    national_names:bool=false,"Text","Prefer national names","boolean";
    point_symbols:Points=Points::Simplified,"Symbols","Point symbols",Points::values();
    boundaries:Boundaries=Boundaries::Plain,"Symbols","Area boundaries",Boundaries::values();
    full_sectors:bool=false,"Symbols","Full length light sector lines","boolean";
    unknown_objects:bool=false,"Symbols","Show unrecognized objects","boolean";
    scamin:bool=true,"Accuracy","Honor minimum display scale (SCAMIN)","boolean";
    quality:bool=false,"Accuracy","Survey quality (CATZOC)","boolean";
    low_accuracy:bool=true,"Accuracy","Low positional accuracy marks","boolean";
    coverage:bool=false,"Accuracy","Chart coverage outlines","boolean";
    overscale:bool=false,"Accuracy","Overscale pattern","boolean";
    highlight_info:bool=false,"Accuracy","Mark additional information","boolean";
    highlight_documents:bool=false,"Accuracy","Mark document references","boolean";
    date:Option<NaiveDate>=None,"Dates","Viewing date","date";
    end_date:Option<NaiveDate>=None,"Dates","Through (optional)","date";
    highlight_dates:bool=false,"Dates","Mark date-dependent objects","boolean";
    update_review:bool=false,"Updates","Highlight latest correction","boolean";
}

impl DisplaySettings {
    pub fn validate(&self) -> Result<(), &'static str> {
        if [
            self.shallow_contour,
            self.deep_contour,
            self.safety_contour,
            self.safety_depth,
        ]
        .iter()
        .any(|d| !d.is_finite() || !(0.0..=40000.).contains(d))
        {
            return Err("Depths must be finite and between 0 and 40000 metres");
        }
        if !matches!(self.depth_shades, 2 | 4)
            || self.depth_shades == 4
                && !(self.shallow_contour <= self.safety_contour
                    && self.safety_contour <= self.deep_contour)
        {
            return Err("Use 2 or 4 shades. Four shades require shallow <= safety contour <= deep");
        }
        if self
            .end_date
            .is_some_and(|e| self.date.is_none_or(|s| s > e))
            || [self.date, self.end_date]
                .into_iter()
                .flatten()
                .any(|d| !(1..=9999).contains(&d.year()))
        {
            return Err("Use YYYY-MM-DD with viewing date before or equal to end date");
        }
        if !self.show_groups.is_disjoint(&self.hide_groups)
            || !self.show_classes.is_disjoint(&self.hide_classes)
        {
            return Err("Cannot both show and hide the same class or group");
        }
        if self
            .show_groups
            .union(&self.hide_groups)
            .any(|g| !GROUPS.iter().any(|x| x.0 == g))
            || self
                .text_groups
                .iter()
                .any(|g| !TEXT_GROUPS.iter().any(|x| x.0 == g))
        {
            return Err("Unknown viewing or text group");
        }
        if !self.show_classes.is_empty() || !self.hide_classes.is_empty() {
            let classes = crate::render::classes()?;
            if self
                .show_classes
                .union(&self.hide_classes)
                .any(|c| !classes.contains_key(c))
            {
                return Err("Unknown S-57 object class");
            }
        }
        Ok(())
    }
    pub fn shows(&self, group: &str, standard: bool, class: &str) -> bool {
        self.show_classes.contains(class)
            || (!self.hide_classes.contains(class) && self.group(group, standard))
    }
    pub fn group(&self, group: &str, standard: bool) -> bool {
        self.show_groups.contains(group)
            || (!self.hide_groups.contains(group) && (standard || self.display == Display::All))
    }
    pub fn label(&self, id: u8) -> bool {
        let key = match id {
            10 | 11 => "important",
            21 => "aids",
            23 => "lights",
            24 => "notes",
            25 => "seabed",
            26 | 31 => "names",
            27 => "magnetic",
            28 => "heights",
            29 => "berths",
            30 => "currents",
            _ => "other",
        };
        match self.text {
            Text::All => true,
            Text::None => false,
            Text::Important => key == "important",
            Text::Custom => self.text_groups.contains(key),
        }
    }
    pub fn dated(&self, a: &BTreeMap<String, String>) -> bool {
        let mut start = self.date.unwrap_or_else(|| Utc::now().date_naive());
        let mut end = self.end_date.unwrap_or(start);
        // S-57 Appendix A chapter 2. A periodic bound can be a full date,
        // an annual month-day or an annual month. Unknown bounds do not hide data.
        let date = |key| {
            a.get(key)
                .filter(|v| v.len() == 8 && v.bytes().all(|b| b.is_ascii_digit()))
                .and_then(|s| NaiveDate::parse_from_str(s, "%Y%m%d").ok())
        };
        for d in ["DATSTA", "PERSTA"].into_iter().filter_map(date) {
            start = start.max(d);
        }
        for d in ["DATEND", "PEREND"].into_iter().filter_map(date) {
            end = end.min(d);
        }
        if start > end {
            return false;
        }
        let season = |k: &str, end_of_month: bool| -> Option<u32> {
            let s = a.get(k)?.strip_prefix("--")?;
            if !s.bytes().all(|b| b.is_ascii_digit()) {
                return None;
            }
            match s.len() {
                2 => {
                    let m = s.parse::<u32>().ok().filter(|v| (1..=12).contains(v))?;
                    // Compare with real calendar dates. Day 31 includes all days of shorter months.
                    Some(m * 100 + if end_of_month { 31 } else { 1 })
                }
                4 => {
                    let value = s.parse::<u32>().ok()?;
                    NaiveDate::from_ymd_opt(2000, value / 100, value % 100)?;
                    Some(value)
                }
                _ => None,
            }
        };
        let (Some(from), Some(to)) = (season("PERSTA", false), season("PEREND", true)) else {
            return true;
        };
        if from == 229 && (229..300).contains(&to) {
            // A leap-day-only season needs a real February 29 in the interval.
            return (start.year()..=end.year()).any(|year| {
                NaiveDate::from_ymd_opt(year, 2, 29).is_some_and(|day| (start..=end).contains(&day))
            });
        }
        let md = |d: NaiveDate| d.month() * 100 + d.day();
        let overlaps = |s, e| {
            if from <= to {
                s <= to && e >= from
            } else {
                s <= to || e >= from
            }
        };
        match end.year() - start.year() {
            0 => overlaps(md(start), md(end)),
            1 => overlaps(md(start), 1231) || overlaps(101, md(end)),
            _ => true,
        }
    }
}

#[derive(Clone, Debug, Serialize)]
pub struct Presentation {
    pub default_profile: String,
    pub profiles: BTreeMap<String, DisplaySettings>,
}

impl Default for Presentation {
    fn default() -> Self {
        Self {
            default_profile: "standard".into(),
            profiles: BTreeMap::from([("standard".into(), DisplaySettings::default())]),
        }
    }
}

#[derive(Deserialize, Default)]
#[serde(default, deny_unknown_fields)]
struct Input {
    default_profile: Option<String>,
    defaults: DisplaySettings,
    #[serde(deserialize_with = "crate::config::unique_map")]
    profiles: BTreeMap<String, Patch>,
}
#[derive(Deserialize)]
struct Patch(#[serde(deserialize_with = "crate::config::unique_map")] BTreeMap<String, Value>);

impl<'de> Deserialize<'de> for Presentation {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        use serde::de::Error;
        let raw = Input::deserialize(d)?;
        raw.defaults.validate().map_err(Error::custom)?;
        let mut out = Self::default();
        if raw.defaults != DisplaySettings::default() {
            out.default_profile = "server".into();
            out.profiles.insert("server".into(), raw.defaults.clone());
        }
        for (id, Patch(patch)) in raw.profiles {
            if id.is_empty()
                || id.len() > 48
                || !id
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"_-".contains(&b))
                || matches!(
                    id.as_str(),
                    "day" | "dusk" | "night" | "default" | "server" | "standard" | "custom"
                )
            {
                return Err(Error::custom(format!(
                    "Invalid or reserved presentation profile {id}"
                )));
            }
            let mut v = serde_json::to_value(&raw.defaults).map_err(Error::custom)?;
            v.as_object_mut().unwrap().extend(patch);
            let settings: DisplaySettings = serde_json::from_value(v).map_err(Error::custom)?;
            settings.validate().map_err(Error::custom)?;
            out.profiles.insert(id, settings);
        }
        if let Some(name) = raw.default_profile {
            out.default_profile = name
        }
        if !out.profiles.contains_key(&out.default_profile) {
            return Err(Error::custom("Unknown default profile"));
        }
        Ok(out)
    }
}
impl Presentation {
    pub fn metadata(&self) -> Result<Value, &'static str> {
        Ok(
            json!({"version":1,"fields":fields(),"profiles":self.profiles,"default_profile":self.default_profile,
            "groups":GROUPS,"text_groups":TEXT_GROUPS,"classes":crate::render::classes()?,
            "colors":crate::render::depth_colors()?}),
        )
    }
    pub fn resolve(
        &self,
        profile: Option<&str>,
        query: &std::collections::HashMap<String, String>,
        today: NaiveDate,
    ) -> Result<DisplaySettings, &'static str> {
        let base = self
            .profiles
            .get(profile.unwrap_or(&self.default_profile))
            .ok_or("Unknown ENC profile")?;
        let mut s = base.clone();
        if query.keys().any(|k| {
            k.starts_with("ENC_") && k != "ENC_PROFILE" && !crate::ogc::overview_parameter(k)
        }) {
            let mut obj = serde_json::to_value(base).unwrap();
            for (key, v) in query {
                let Some(name) = key.strip_prefix("ENC_") else {
                    continue;
                };
                if name == "PROFILE" || crate::ogc::overview_parameter(key) {
                    continue;
                }
                let dest = obj
                    .get_mut(name.to_ascii_lowercase())
                    .ok_or("Unknown ENC parameter")?;
                *dest = match dest {
                    Value::Array(_) => json!(v
                        .split(',')
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .collect::<BTreeSet<_>>()),
                    Value::Bool(_) => match v.to_ascii_lowercase().as_str() {
                        "true" | "1" => json!(true),
                        "false" | "0" => json!(false),
                        _ => return Err("Expected true or false"),
                    },
                    Value::Number(_) if name == "DEPTH_SHADES" => {
                        json!(v.parse::<u8>().map_err(|_| "Invalid depth shades")?)
                    }
                    Value::Number(_) => json!(v.parse::<f64>().map_err(|_| "Invalid depth")?),
                    _ if matches!(name, "DATE" | "END_DATE") && v.is_empty() => Value::Null,
                    _ => json!(v),
                }
            }
            s = serde_json::from_value(obj).map_err(|_| "Invalid ENC setting or date")?;
            s.validate()?;
        }
        // A single wire representation for zero matters for tile keys.
        for z in [
            &mut s.safety_contour,
            &mut s.safety_depth,
            &mut s.shallow_contour,
            &mut s.deep_contour,
        ] {
            if *z == 0. {
                *z = 0.;
            }
        }
        s.date.get_or_insert(today);
        Ok(s)
    }
    pub fn cacheable(&self, s: &DisplaySettings, today: NaiveDate) -> bool {
        if self.profiles.values().any(|p| p == s) {
            return true;
        }
        if s.date != Some(today) {
            return false;
        }
        let mut follows_today = s.clone();
        follows_today.date = None;
        self.profiles.values().any(|p| *p == follows_today)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;

    fn date(s: &str) -> NaiveDate {
        s.parse().unwrap()
    }
    fn query(kv: &[(&str, &str)]) -> HashMap<String, String> {
        kv.iter()
            .map(|(k, v)| (format!("ENC_{k}"), v.to_string()))
            .collect()
    }

    #[test]
    fn discovery_describes_every_setting_and_immutable_standard() {
        let p = Presentation::default();
        let m = p.metadata().unwrap();
        let fields: Codes = m["fields"]
            .as_array()
            .unwrap()
            .iter()
            .map(|f| f["key"].as_str().unwrap().to_owned())
            .collect();
        assert_eq!(
            fields,
            m["profiles"]["standard"]
                .as_object()
                .unwrap()
                .keys()
                .cloned()
                .collect()
        );
        assert!(m["classes"]["BOYLAT"].is_object());
        assert!(m["classes"]["ownshp"].is_null());
        assert_eq!(m["classes"]["LNDARE"]["locked"], true);
        let s = &p.profiles["standard"];
        assert_eq!(
            (s.display, s.depth_shades, s.depth_units, s.text),
            (Display::Standard, 2, Units::Metres, Text::None)
        );
        assert_eq!(
            (
                s.shallow_contour,
                s.safety_contour,
                s.safety_depth,
                s.deep_contour
            ),
            (2., 30., 30., 30.)
        );
        assert!(!s.group("soundings", false) && s.scamin && s.low_accuracy);
    }
    #[test]
    fn profiles_inherit_and_query_overrides_are_canonical() {
        let p: Presentation = serde_yaml_ng::from_str(
            "defaults: {safety_depth: 7}\nprofiles:\n  port: {show_groups: [soundings, cables]}",
        )
        .unwrap();
        let day = date("2026-01-28");
        assert_eq!(p.default_profile, "server");
        let resolve = |profile, kv: &[(&str, &str)]| p.resolve(profile, &query(kv), day).unwrap();
        let port = resolve(Some("port"), &[]);
        assert_eq!(port.safety_depth, 7.);
        assert_eq!(port.date, Some(day));
        assert_eq!(resolve(Some("standard"), &[]).safety_depth, 30.);
        let same = resolve(
            None,
            &[
                ("SAFETY_DEPTH", "7.00"),
                ("SHOW_GROUPS", " cables,soundings,cables"),
                ("SCAMIN", "1"),
            ],
        );
        assert_eq!(
            serde_json::to_vec(&port).unwrap(),
            serde_json::to_vec(&same).unwrap()
        );
        assert!(p.cacheable(&same, day));
        assert!(!p.cacheable(&same, day.succ_opt().unwrap()));
        assert_eq!(
            resolve(Some("port"), &[("SHOW_GROUPS", "")]),
            resolve(None, &[])
        );
        assert!(!p.cacheable(&resolve(None, &[("SAFETY_DEPTH", "8")]), day));
        assert_eq!(port, resolve(Some("port"), &[]));
        for bad in [
            "profiles: {standard: {}}",
            "profiles: {custom: {}}",
            "profiles: {port: {}, port: {}}",
            "profiles: {port: {safety_depth: 2, safety_depth: 3}}",
            "profiles: {day: {}}",
            "profiles: {a: {typo: 1}}",
            "defaults: {safety_depth: -.inf}",
            "default_profile: missing",
        ] {
            assert!(
                serde_yaml_ng::from_str::<Presentation>(bad).is_err(),
                "{bad}"
            );
        }
    }
    #[test]
    fn reject_invalid_settings_before_render() {
        let p = Presentation::default();
        let today = date("2026-01-01");
        assert!(p.resolve(Some("missing"), &query(&[]), today).is_err());
        for bad in [
            vec![("SAFETY_DEPTH", "NaN")],
            vec![("SAFETY_DEPTH", "-1")],
            vec![("SAFETY_DEPTH", "40001")],
            vec![("DEPTH_SHADES", "3")],
            vec![("TYPO", "true")],
            vec![("SCAMIN", "yes")],
            vec![("SHOW_GROUPS", "fake")],
            vec![("HIDE_CLASSES", "ZZZZZZ")],
            vec![("TEXT_GROUPS", "wrong")],
            vec![("SHOW_GROUPS", "lights"), ("HIDE_GROUPS", "lights")],
            vec![("SHOW_CLASSES", "LIGHTS"), ("HIDE_CLASSES", "LIGHTS")],
            vec![("DEPTH_SHADES", "4"), ("SAFETY_CONTOUR", "31")],
            vec![("DEPTH_SHADES", "4"), ("SHALLOW_CONTOUR", "31")],
            vec![("DATE", "2026-02-29")],
            vec![("END_DATE", "2026-02-20")],
            vec![("DATE", "2026-03-01"), ("END_DATE", "2026-02-20")],
        ] {
            assert!(p.resolve(None, &query(&bad), today).is_err(), "{bad:?}");
        }
    }
    #[test]
    fn filter_by_intersection_of_absolute_and_recurring_dates() {
        let mut s = DisplaySettings {
            date: Some(date("2026-01-01")),
            ..Default::default()
        };
        let mut a = BTreeMap::from([
            ("PERSTA".into(), "--1201".into()),
            ("PEREND".into(), "--0201".into()),
        ]);
        assert!(s.dated(&a));
        s.date = Some(date("2026-02-02"));
        assert!(!s.dated(&a));
        s.end_date = Some(date("2027-01-01"));
        assert!(s.dated(&a));
        a.insert("DATEND".into(), "20261001".into());
        assert!(!s.dated(&a));
        a.insert("PERSTA".into(), "--1001".into());
        a.insert("PEREND".into(), "--1031".into());
        assert!(s.dated(&a)); // inclusive boundary
        a.insert("DATSTA".into(), "20261002".into());
        assert!(!s.dated(&a));
        let period = |from: &str, to: &str| {
            BTreeMap::from([
                ("PERSTA".into(), from.to_owned()),
                ("PEREND".into(), to.to_owned()),
            ])
        };
        assert!(s.dated(&period("--02", "--02")));
        assert!(!s.dated(&period("20250201", "20250331")));
        assert!(s.dated(&period("20260201", "20260331")));
        assert!(!s.dated(&period("--0229", "--0229")));
        s.end_date = Some(date("2028-02-29"));
        assert!(s.dated(&period("--0229", "--0229")));
    }
    #[test]
    fn text_selection_and_conversions_are_independent_of_display_category() {
        let s = DisplaySettings {
            text: Text::Custom,
            text_groups: Codes::from(["names".into()]),
            ..Default::default()
        };
        assert!(s.label(26) && s.label(31) && !s.label(23) && !s.label(10));
        let s = DisplaySettings {
            text: Text::Important,
            ..s
        };
        assert!(s.label(10) && s.label(11) && !s.label(26));
        assert_eq!(Units::Feet.convert(3.048), 10.);
        assert_eq!(Units::Fathoms.convert(1.8288), 1.);
    }
}
