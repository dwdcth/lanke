//! Visual engine event ring-buffer log with secret redaction and raw gating (ZERO `cpui`).

use std::collections::VecDeque;

use kata_engine::redact_secrets;

pub const ENGINE_LOG_CAPACITY: usize = 300;
const RAW_DETAIL_MAX_CHARS: usize = 400;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EngineLogCategory {
    Info,
    Analysis,
    Play,
    Warning,
    Error,
    Raw,
}

impl EngineLogCategory {
    pub fn tag(self) -> &'static str {
        match self {
            EngineLogCategory::Info => "INFO",
            EngineLogCategory::Analysis => "EVAL",
            EngineLogCategory::Play => "PLAY",
            EngineLogCategory::Warning => "WARN",
            EngineLogCategory::Error => "ERR",
            EngineLogCategory::Raw => "RAW",
        }
    }
}

#[derive(Debug, Clone)]
pub struct EngineLogEntry {
    pub seq: u64,
    pub timestamp: String,
    pub category: EngineLogCategory,
    pub summary: String,
    pub detail: Option<String>,
}

#[derive(Debug, Default)]
pub struct EngineLogState {
    pub entries: VecDeque<EngineLogEntry>,
    next_seq: u64,
    pub show_raw: bool,
}

fn truncate_chars(text: &str, max_chars: usize) -> String {
    if text.chars().count() <= max_chars {
        return text.to_string();
    }
    let mut out: String = text.chars().take(max_chars).collect();
    out.push('…');
    out
}

fn now_hms() -> String {
    kata_core::format_local_hms()
}

impl EngineLogState {
    pub fn push(
        &mut self,
        category: EngineLogCategory,
        summary: impl Into<String>,
        detail: Option<String>,
    ) {
        if category == EngineLogCategory::Raw && !self.show_raw {
            return;
        }
        let seq = self.next_seq;
        self.next_seq = self.next_seq.wrapping_add(1);
        let safe_summary = redact_secrets(&summary.into());
        let safe_detail = detail
            .filter(|d| !d.trim().is_empty())
            .map(|d| truncate_chars(&redact_secrets(&d), RAW_DETAIL_MAX_CHARS));
        while self.entries.len() >= ENGINE_LOG_CAPACITY {
            self.entries.pop_front();
        }
        self.entries.push_back(EngineLogEntry {
            seq,
            timestamp: now_hms(),
            category,
            summary: safe_summary,
            detail: safe_detail,
        });
    }

    pub fn clear(&mut self) {
        self.entries.clear();
    }

    pub fn export_text(&self) -> String {
        let mut out = String::new();
        for e in &self.entries {
            out.push_str(&format!(
                "[{}] [{}] {}",
                e.timestamp,
                e.category.tag(),
                e.summary
            ));
            if let Some(d) = &e.detail {
                out.push_str("\n  ");
                out.push_str(d);
            }
            out.push('\n');
        }
        out
    }
}
