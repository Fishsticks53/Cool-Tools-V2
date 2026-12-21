//! The tool registry (FR-X-001): seven tools, fixed at compile time.
//! WorkspacePilot is retired (BR-WP-001) and must not appear here.

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Group {
    /// One-shot tools ("Start something" on Home).
    Start,
    /// Ongoing tools with live status ("Keep things in order").
    Order,
}

#[derive(Debug, Clone, Copy)]
pub struct Tool {
    /// Page index in the UI; also the Ctrl+N shortcut.
    pub page: i32,
    pub name: &'static str,
    pub verb: &'static str,
    pub glyph: &'static str,
    pub group: Group,
    pub ready: bool,
    pub stage: &'static str,
}

pub const TOOLS: [Tool; 7] = [
    Tool {
        page: 1,
        name: "CodePack",
        verb: "Pack a project for an AI assistant",
        glyph: "▣",
        group: Group::Start,
        ready: true,
        stage: "stage 2",
    },
    Tool {
        page: 2,
        name: "AgentSync",
        verb: "Keep agent instructions in sync",
        glyph: "⇄",
        group: Group::Order,
        ready: true,
        stage: "stage 3",
    },
    Tool {
        page: 3,
        name: "JSONLab",
        verb: "Format, query, convert and compare JSON",
        glyph: "{}",
        group: Group::Start,
        ready: true,
        stage: "stage 1",
    },
    Tool {
        page: 4,
        name: "Key Vault",
        verb: "Keep API keys encrypted",
        glyph: "⚿",
        group: Group::Order,
        ready: true,
        stage: "stage 5",
    },
    Tool {
        page: 5,
        name: "PortPilot",
        verb: "See and free busy ports",
        glyph: "⌁",
        group: Group::Order,
        ready: true,
        stage: "stage 4",
    },
    Tool {
        page: 6,
        name: "MarkItDown",
        verb: "Convert documents to Markdown",
        glyph: "▤",
        group: Group::Start,
        ready: false,
        stage: "stage 6",
    },
    Tool {
        page: 7,
        name: "SyncPilot",
        verb: "Keep repositories up to date",
        glyph: "⟳",
        group: Group::Order,
        ready: true,
        stage: "stage 3",
    },
];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn seven_tools_with_unique_pages_and_no_workspacepilot() {
        assert_eq!(TOOLS.len(), 7);
        let mut pages: Vec<i32> = TOOLS.iter().map(|t| t.page).collect();
        pages.sort();
        assert_eq!(pages, [1, 2, 3, 4, 5, 6, 7]);
        assert!(
            TOOLS
                .iter()
                .all(|t| !t.name.to_lowercase().contains("workspace"))
        );
    }

    #[test]
    fn only_built_tools_are_marked_ready() {
        let ready: Vec<&str> = TOOLS.iter().filter(|t| t.ready).map(|t| t.name).collect();
        assert_eq!(
            ready,
            [
                "CodePack",
                "AgentSync",
                "JSONLab",
                "Key Vault",
                "PortPilot",
                "SyncPilot"
            ]
        );
    }
}
