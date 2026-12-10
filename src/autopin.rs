//! Auto-pin: pacotes que se atualizam sozinhos ou exigem upgrade explícito não devem ser
//! atualizados em lote pelo Ulpio.

use crate::catalog::manifest::EffectiveInstaller;

pub const KNOWN_SELF_UPDATING: &[&str] = &[
    "Discord.Discord",
    "Valve.Steam",
    "Anthropic.Claude",
    "Anthropic.ClaudeCode",
    "Google.Chrome",
    "Mozilla.Firefox",
    "Zen-Team.Zen-Browser",
    "Spotify.Spotify",
    "Microsoft.Edge",
    "Microsoft.Teams",
    "SlackTechnologies.Slack",
    "Zoom.Zoom",
];

pub fn should_auto_pin(id: &str, inst: &EffectiveInstaller) -> bool {
    inst.require_explicit_upgrade || is_known_self_updating(id)
}

pub fn is_known_self_updating(id: &str) -> bool {
    KNOWN_SELF_UPDATING.iter().any(|k| k.eq_ignore_ascii_case(id))
}
