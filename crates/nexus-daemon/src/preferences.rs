//! Strongly-typed UI preferences & custom theme presets validation for
//! theONEBOT (`GET/PUT /api/v1/preferences`).
//!
//! Zero arbitrary CSS or HTML strings are ever accepted or stored: every field
//! is an enum, bounded number, validated `#RRGGBB` hex color, or short label.

use std::collections::HashSet;

use nexus_ledger::Ledger;
use nexus_protocol::lang::Lang;
use serde::{Deserialize, Serialize};

pub const MAX_PREFERENCES_BYTES: usize = 64 * 1024;
pub const MAX_CUSTOM_PRESETS: usize = 32;
pub const PREFERENCES_SCHEMA_VERSION: u32 = 1;

/// Row of `ui_preferences` with the owner's language. Apart from the theme
/// payload because the daemon itself reads it, before any dashboard connects.
const LANGUAGE_PROFILE_KEY: &str = "language:v1";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct LanguagePreference {
    pub language: Lang,
}

/// The language the owner chose, or `None` while they have not chosen one.
pub async fn load_language(ledger: &Ledger) -> anyhow::Result<Option<Lang>> {
    let Some((raw, _)) = ledger.get_ui_preferences(LANGUAGE_PROFILE_KEY).await? else {
        return Ok(None);
    };
    Ok(Some(
        serde_json::from_str::<LanguagePreference>(&raw)?.language,
    ))
}

pub async fn save_language(ledger: &Ledger, language: Lang, ts: i64) -> anyhow::Result<()> {
    let raw = serde_json::to_string(&LanguagePreference { language })?;
    ledger
        .upsert_ui_preferences(LANGUAGE_PROFILE_KEY, &raw, ts)
        .await?;
    Ok(())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum SurfaceEngine {
    Studio,
    LiquidGlass,
    Glassmorphism,
    Neumorphism,
    Retro,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum OverlayEngine {
    None,
    LiquidGlass,
    Glassmorphism,
    Neumorphism,
    Retro,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ColorMode {
    Dark,
    Light,
    Auto,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum RadiusScale {
    Sharp,
    Balanced,
    Rounded,
    Pill,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum DensityMode {
    Compact,
    Balanced,
    Comfortable,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum FontChoice {
    System,
    Inter,
    Mono,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum MotionProfile {
    Cinematic,
    Snappy,
    Eco,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ThemeConfig {
    pub surface: SurfaceEngine,
    pub overlay: OverlayEngine,
    pub color_mode: ColorMode,
    pub accent_hex: String,
    pub blur_px: u8,
    pub translucency: f32,
    pub neu_depth: u8,
    pub retro_scanlines: u8,
    pub retro_grain: u8,
    pub radius_scale: RadiusScale,
    pub density: DensityMode,
    pub font_family: FontChoice,
    pub font_scale: f32,
    pub motion_profile: MotionProfile,
}

impl Default for ThemeConfig {
    fn default() -> Self {
        Self {
            surface: SurfaceEngine::Studio,
            overlay: OverlayEngine::None,
            color_mode: ColorMode::Dark,
            accent_hex: "#e6a83e".to_owned(),
            blur_px: 0,
            translucency: 0.95,
            neu_depth: 40,
            retro_scanlines: 0,
            retro_grain: 0,
            radius_scale: RadiusScale::Balanced,
            density: DensityMode::Balanced,
            font_family: FontChoice::System,
            font_scale: 1.0,
            motion_profile: MotionProfile::Snappy,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CustomPreset {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub tagline: Option<String>,
    pub config: ThemeConfig,
    #[serde(default)]
    pub updated_at: i64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UiPreferencesPayload {
    #[serde(default = "default_version")]
    pub version: u32,
    #[serde(default = "default_active_preset_id")]
    pub active_preset_id: Option<String>,
    #[serde(default)]
    pub active_config: ThemeConfig,
    #[serde(default)]
    pub custom_presets: Vec<CustomPreset>,
    #[serde(default = "default_true")]
    pub sync_theme_across_devices: bool,
    #[serde(default)]
    pub auto_optimize_threshold_chars: usize,
}

fn default_version() -> u32 {
    PREFERENCES_SCHEMA_VERSION
}

fn default_active_preset_id() -> Option<String> {
    Some("signet-liquid".to_owned())
}

fn default_true() -> bool {
    true
}

impl Default for UiPreferencesPayload {
    fn default() -> Self {
        Self {
            version: PREFERENCES_SCHEMA_VERSION,
            active_preset_id: default_active_preset_id(),
            active_config: ThemeConfig::default(),
            custom_presets: Vec::new(),
            sync_theme_across_devices: true,
            auto_optimize_threshold_chars: 0,
        }
    }
}

fn is_valid_hex_color(s: &str) -> bool {
    let bytes = s.as_bytes();
    bytes.len() == 7 && bytes[0] == b'#' && bytes[1..].iter().all(|b| b.is_ascii_hexdigit())
}

fn is_valid_preset_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 48
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

fn validate_theme_config(cfg: &mut ThemeConfig, ctx: &str) -> Result<(), String> {
    let trimmed_hex = cfg.accent_hex.trim().to_ascii_lowercase();
    if !is_valid_hex_color(&trimmed_hex) {
        return Err(format!(
            "{ctx}: accentHex must be a 6-digit hex color (#RRGGBB)"
        ));
    }
    cfg.accent_hex = trimmed_hex;

    if cfg.blur_px > 32 {
        return Err(format!("{ctx}: blurPx must be within 0..=32"));
    }
    if !cfg.translucency.is_finite() || !(0.15..=0.95).contains(&cfg.translucency) {
        return Err(format!("{ctx}: translucency must be within 0.15..=0.95"));
    }
    if cfg.neu_depth > 100 {
        return Err(format!("{ctx}: neuDepth must be within 0..=100"));
    }
    if cfg.retro_scanlines > 100 {
        return Err(format!("{ctx}: retroScanlines must be within 0..=100"));
    }
    if cfg.retro_grain > 100 {
        return Err(format!("{ctx}: retroGrain must be within 0..=100"));
    }
    if !cfg.font_scale.is_finite() || !(0.90..=1.15).contains(&cfg.font_scale) {
        return Err(format!("{ctx}: fontScale must be within 0.90..=1.15"));
    }
    Ok(())
}

impl UiPreferencesPayload {
    pub fn validate_and_normalize(&mut self, now_ts: i64) -> Result<(), String> {
        if self.version != PREFERENCES_SCHEMA_VERSION {
            return Err(format!(
                "unsupported preferences version `{}` (expected {})",
                self.version, PREFERENCES_SCHEMA_VERSION
            ));
        }

        if let Some(ref mut pid) = self.active_preset_id {
            let trimmed = pid.trim().to_owned();
            if trimmed.is_empty() {
                self.active_preset_id = None;
            } else if !is_valid_preset_id(&trimmed) {
                return Err("activePresetId must match [a-zA-Z0-9_-]{1,48}".into());
            } else {
                *pid = trimmed;
            }
        }

        validate_theme_config(&mut self.active_config, "activeConfig")?;

        if self.custom_presets.len() > MAX_CUSTOM_PRESETS {
            return Err(format!(
                "customPresets exceeds max limit of {MAX_CUSTOM_PRESETS}"
            ));
        }

        let mut seen_ids = HashSet::with_capacity(self.custom_presets.len());
        for (idx, preset) in self.custom_presets.iter_mut().enumerate() {
            preset.id = preset.id.trim().to_owned();
            if !is_valid_preset_id(&preset.id) {
                return Err(format!(
                    "customPresets[{idx}].id must match [a-zA-Z0-9_-]{{1,48}}"
                ));
            }
            if !seen_ids.insert(preset.id.clone()) {
                return Err(format!("duplicate custom preset id `{}`", preset.id));
            }

            preset.name = preset.name.trim().to_owned();
            let name_chars = preset.name.chars().count();
            if name_chars == 0 || name_chars > 48 {
                return Err(format!(
                    "customPresets[{idx}].name must be 1..=48 characters"
                ));
            }
            if preset.name.chars().any(|c| c.is_control()) {
                return Err(format!(
                    "customPresets[{idx}].name cannot contain control characters"
                ));
            }

            if let Some(ref mut tag) = preset.tagline {
                let clean = tag.trim().to_owned();
                if clean.is_empty() {
                    preset.tagline = None;
                } else if clean.chars().count() > 80 || clean.chars().any(|c| c.is_control()) {
                    return Err(format!(
                        "customPresets[{idx}].tagline must be <= 80 printable characters"
                    ));
                } else {
                    *tag = clean;
                }
            }

            validate_theme_config(&mut preset.config, &format!("customPresets[{idx}].config"))?;
            if preset.updated_at <= 0 {
                preset.updated_at = now_ts;
            }
        }

        if self.auto_optimize_threshold_chars != 0
            && !(1_500..=20_000).contains(&self.auto_optimize_threshold_chars)
        {
            return Err("autoOptimizeThresholdChars must be 0 (off) or within 1500..=20000".into());
        }

        let serialized_len = serde_json::to_vec(self)
            .map_err(|e| format!("failed to encode preferences: {e}"))?
            .len();
        if serialized_len > MAX_PREFERENCES_BYTES {
            return Err(format!(
                "preferences payload exceeds {MAX_PREFERENCES_BYTES} bytes"
            ));
        }

        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_preferences_are_valid() {
        let mut p = UiPreferencesPayload::default();
        assert!(p.validate_and_normalize(1_700_000_000).is_ok());
    }

    #[test]
    fn default_surface_is_matte_and_saved_glass_still_loads() {
        let json = serde_json::to_string(&ThemeConfig::default()).unwrap();
        assert!(json.contains(r#""surface":"studio""#), "{json}");
        assert!(json.contains(r#""retroGrain":0"#), "{json}");

        let saved = json.replace(r#""surface":"studio""#, r#""surface":"liquid-glass""#);
        let cfg: ThemeConfig = serde_json::from_str(&saved).unwrap();
        assert_eq!(cfg.surface, SurfaceEngine::LiquidGlass);
    }

    #[test]
    fn rejects_invalid_hex_duplicate_ids_and_out_of_range_values() {
        let mut bad_hex = UiPreferencesPayload::default();
        bad_hex.active_config.accent_hex = "red;background:url(x)".into();
        assert!(bad_hex.validate_and_normalize(1).is_err());

        let mut bad_blur = UiPreferencesPayload::default();
        bad_blur.active_config.blur_px = 40;
        assert!(bad_blur.validate_and_normalize(1).is_err());

        let mut bad_thresh = UiPreferencesPayload {
            auto_optimize_threshold_chars: 500,
            ..Default::default()
        };
        assert!(bad_thresh.validate_and_normalize(1).is_err());

        let p1 = CustomPreset {
            id: "my-glass".into(),
            name: "My Glass".into(),
            tagline: Some("Custom".into()),
            config: ThemeConfig::default(),
            updated_at: 10,
        };
        let mut dup = UiPreferencesPayload {
            custom_presets: vec![p1.clone(), p1],
            ..Default::default()
        };
        assert!(dup.validate_and_normalize(1).is_err());
    }

    #[test]
    fn enforces_max_32_custom_presets() {
        let mut p = UiPreferencesPayload::default();
        for i in 0..=MAX_CUSTOM_PRESETS {
            p.custom_presets.push(CustomPreset {
                id: format!("preset-{i}"),
                name: format!("Preset {i}"),
                tagline: None,
                config: ThemeConfig::default(),
                updated_at: 100,
            });
        }
        assert!(p.validate_and_normalize(100).is_err());
    }
}
