//! AgentSync: one set of instructions for Claude Code, Codex and
//! Antigravity (SRS 3.2). The app only ever edits a clearly marked block
//! inside each agent's file; text written by hand outside the block is
//! kept as it is.

pub mod agents;
pub mod block;
pub mod diff;
pub mod plan;
pub mod presets;
pub mod state;

pub use agents::{Agent, Scope};

/// How one agent's text relates to the global text.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Mode {
    /// Use the global text as it is.
    #[default]
    Inherit,
    /// Global text, then this agent's addition.
    Append,
    /// Only this agent's text.
    Replace,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct AgentLayer {
    pub mode: Mode,
    pub text: String,
}

/// The instructions being edited: a global text plus a layer per agent.
#[derive(Debug, Clone, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct InstructionSet {
    pub global: String,
    pub claude: AgentLayer,
    pub codex: AgentLayer,
    pub antigravity: AgentLayer,
}

impl InstructionSet {
    pub fn layer(&self, a: Agent) -> &AgentLayer {
        match a {
            Agent::Claude => &self.claude,
            Agent::Codex => &self.codex,
            Agent::Antigravity => &self.antigravity,
        }
    }

    pub fn layer_mut(&mut self, a: Agent) -> &mut AgentLayer {
        match a {
            Agent::Claude => &mut self.claude,
            Agent::Codex => &mut self.codex,
            Agent::Antigravity => &mut self.antigravity,
        }
    }

    /// The text that goes inside the agent's managed block.
    pub fn effective(&self, a: Agent) -> String {
        let l = self.layer(a);
        let g = self.global.trim_end();
        let t = l.text.trim_end();
        match l.mode {
            Mode::Inherit => g.to_string(),
            Mode::Replace => t.to_string(),
            Mode::Append if g.is_empty() => t.to_string(),
            Mode::Append if t.is_empty() => g.to_string(),
            Mode::Append => format!("{g}\n\n{t}"),
        }
    }
}

/// FNV-1a 64-bit, used only to notice whether a block changed since the
/// app wrote it (not for security).
pub fn fingerprint(text: &str) -> String {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for b in text.as_bytes() {
        h ^= u64::from(*b);
        h = h.wrapping_mul(0x0100_0000_01b3);
    }
    format!("{h:016x}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn effective_text_per_mode() {
        let mut s = InstructionSet {
            global: "Be brief.\n".into(),
            ..Default::default()
        };
        assert_eq!(s.effective(Agent::Claude), "Be brief.");
        s.codex = AgentLayer {
            mode: Mode::Append,
            text: "Run tests.".into(),
        };
        assert_eq!(s.effective(Agent::Codex), "Be brief.\n\nRun tests.");
        s.antigravity = AgentLayer {
            mode: Mode::Replace,
            text: "Only this.".into(),
        };
        assert_eq!(s.effective(Agent::Antigravity), "Only this.");
    }

    #[test]
    fn fingerprint_is_stable() {
        assert_eq!(fingerprint(""), "cbf29ce484222325");
        assert_ne!(fingerprint("a"), fingerprint("b"));
    }
}
