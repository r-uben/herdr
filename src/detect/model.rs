//! Syntactic extraction of the active model name from live CLI footers and launch argv.
//!
//! Model names are never matched against a hardcoded model roster; instead, we parse
//! invariant structural anchors in terminal statuslines/footers and CLI flags.

use super::Agent;

const MAX_MODEL_LABEL_CHARS: usize = 48;
const FOOTER_SCAN_NON_EMPTY_LINES: usize = 10;

/// Extract a compact model label from a pane's bottom detection buffer.
pub fn detect_model_from_screen(agent: Agent, content: &str) -> Option<String> {
    for raw_line in content
        .lines()
        .rev()
        .filter(|line| !is_blank_or_border_line(line))
        .take(FOOTER_SCAN_NON_EMPTY_LINES)
    {
        if let Some(candidate) = extract_progress_bar_statusline_model(raw_line)
            .map(str::to_string)
            .or_else(|| extract_middle_dot_footer_model(raw_line).map(str::to_string))
            .or_else(|| extract_mode_model_effort_footer(raw_line))
            .or_else(|| extract_token_counter_footer_model(raw_line).map(str::to_string))
            .or_else(|| extract_shortcuts_footer_model(raw_line).map(str::to_string))
        {
            if let Some(normalized) = normalize_detected_model(Some(agent), &candidate) {
                return Some(normalized);
            }
        }
    }
    None
}

/// Extract a compact model label from process launch arguments (`-m` / `--model`).
pub fn detect_model_from_argv(agent: Option<Agent>, argv: &[String]) -> Option<String> {
    if let Some(raw) = extract_model_flag_from_tokens(argv.iter().map(String::as_str)) {
        if let Some(normalized) = normalize_detected_model(agent, &raw) {
            return Some(normalized);
        }
    }
    for arg in argv {
        if arg.contains("--model") || arg.contains(" -m ") || arg.starts_with("-m ") {
            let split = split_shell_words(arg);
            if let Some(raw) = extract_model_flag_from_tokens(split.iter().map(String::as_str)) {
                if let Some(normalized) = normalize_detected_model(agent, &raw) {
                    return Some(normalized);
                }
            }
        }
    }
    None
}

fn is_blank_or_border_line(line: &str) -> bool {
    let trimmed = line.trim();
    trimmed.is_empty()
        || trimmed.chars().all(|ch| {
            ch.is_whitespace()
                || matches!(
                    ch,
                    '─' | '━'
                        | '═'
                        | '┄'
                        | '┈'
                        | '-'
                        | '_'
                        | '╭'
                        | '╮'
                        | '╰'
                        | '╯'
                        | '┌'
                        | '┐'
                        | '└'
                        | '┘'
                        | '│'
                        | '┃'
                )
        })
}

fn is_progress_bar_char(ch: char) -> bool {
    matches!(ch, '━' | '─' | '┄' | '█' | '▓' | '▒' | '░' | '▰' | '▱')
}

/// Matches statuslines with a context/usage bar followed by `<digits>%`, e.g.:
/// - `  opus 5.5  ━──────┄ 13% 136k  $6.1`
/// - `gemini carbon (medium)  ━━━────┄ 45% 481k`
/// - ` herdr  │ opus 5.5  ━━━───── 45% 89k`
fn extract_progress_bar_statusline_model(line: &str) -> Option<&str> {
    let mut chars = line.char_indices().peekable();
    while let Some((start_idx, ch)) = chars.next() {
        if !is_progress_bar_char(ch) {
            continue;
        }
        let mut bar_len = 1usize;
        let mut end_idx = start_idx + ch.len_utf8();
        while let Some(&(next_idx, next_ch)) = chars.peek() {
            if is_progress_bar_char(next_ch) {
                bar_len += 1;
                end_idx = next_idx + next_ch.len_utf8();
                chars.next();
            } else {
                break;
            }
        }
        if bar_len < 4 {
            continue;
        }
        let after_bar = line[end_idx..].trim_start_matches([' ', '\t']);
        let digits_len = after_bar
            .bytes()
            .take_while(|byte| byte.is_ascii_digit())
            .count();
        if !(1..=3).contains(&digits_len) || !after_bar[digits_len..].starts_with('%') {
            continue;
        }

        let before_bar = &line[..start_idx];
        let after_pipe = before_bar
            .rsplit(['│', '┃'])
            .next()
            .unwrap_or(before_bar)
            .trim();
        let segment = after_pipe.rsplit(" · ").next().unwrap_or(after_pipe).trim();
        let cleaned = trim_leading_decorations(segment);
        if !cleaned.is_empty() {
            return Some(cleaned);
        }
    }
    None
}

/// Matches `" · "`-separated footers anchored by a path or context segment, e.g.:
/// - `  GPT-6.2 Astra xhigh · ~/repos/research/blue-economy · Critique RA pilot ex…`
/// - `  muse-wonder-full-1.0 · max · ~/.herdr/worktrees/fiscal-ballast · YOLO`
/// - `  deskpad · GPT-6.3-Astra xhigh · Context 78% used · feat/ipad-dashboard · Main [default]`
fn extract_middle_dot_footer_model(line: &str) -> Option<&str> {
    let trimmed = line.trim();
    if !trimmed.contains(" · ") {
        return None;
    }
    let segments: Vec<&str> = trimmed.split(" · ").map(str::trim).collect();
    if segments.len() < 2 {
        return None;
    }
    if segments[1..].iter().copied().any(looks_like_footer_path) {
        let first = trim_leading_decorations(segments[0]);
        return (!first.is_empty()).then_some(first);
    }
    if let Some(rel_idx) = segments[1..]
        .iter()
        .position(|seg| looks_like_context_indicator(seg))
    {
        let ctx_idx = rel_idx + 1;
        let model_idx = if ctx_idx >= 2 { ctx_idx - 1 } else { 0 };
        let candidate = trim_leading_decorations(segments[model_idx]);
        return (!candidate.is_empty()).then_some(candidate);
    }
    None
}

fn looks_like_footer_path(segment: &str) -> bool {
    segment == "~"
        || segment.starts_with("~/")
        || segment.starts_with("~\\")
        || segment.starts_with('/')
        || (segment.len() >= 3
            && segment.as_bytes()[0].is_ascii_alphabetic()
            && segment.as_bytes()[1] == b':'
            && matches!(segment.as_bytes()[2], b'\\' | b'/'))
}

fn looks_like_context_indicator(segment: &str) -> bool {
    if !segment.contains('%') {
        return false;
    }
    let lower = segment.to_ascii_lowercase();
    lower.contains("context") || lower.ends_with("% left") || lower.ends_with("% used")
}

/// Matches right-aligned `<mode> · <model> [· <effort>]` footers (e.g. native Antigravity):
/// - `? for shortcuts                                 auto · Gemini Neon · medium`
/// - `                                                auto · Gemini Neon · medium`
fn extract_mode_model_effort_footer(line: &str) -> Option<String> {
    let trimmed = line.trim();
    let right_group = rsplit_wide_space_column(trimmed).unwrap_or(trimmed);
    if !right_group.contains(" · ") {
        return None;
    }
    let segments: Vec<&str> = right_group.split(" · ").map(str::trim).collect();
    if segments.len() < 2 || !is_agent_mode_badge(segments[0]) {
        return None;
    }
    let model = trim_leading_decorations(segments[1]);
    if model.is_empty() || looks_like_footer_path(model) {
        return None;
    }
    if segments.len() >= 3 && is_effort_badge(segments[2]) {
        return Some(format!("{model} ({})", segments[2]));
    }
    (segments.len() == 2).then(|| model.to_string())
}

fn is_agent_mode_badge(segment: &str) -> bool {
    matches!(
        segment.to_ascii_lowercase().as_str(),
        "auto" | "plan" | "ask" | "manual" | "edit" | "code" | "yolo"
    )
}

fn is_effort_badge(segment: &str) -> bool {
    matches!(
        segment.to_ascii_lowercase().as_str(),
        "minimal" | "low" | "medium" | "high" | "xhigh" | "max"
    )
}

fn rsplit_wide_space_column(s: &str) -> Option<&str> {
    let bytes = s.as_bytes();
    let mut i = bytes.len();
    while i >= 4 {
        if bytes[i - 4..i] == *b"    " {
            let right = s[i..].trim();
            if !right.is_empty() {
                return Some(right);
            }
        }
        i -= 1;
    }
    None
}

/// Matches token-counter footers with right-aligned `<model> [• <effort>]`, e.g.:
/// - `↑186k ↓238k R6.9M W495k CH99.6% 91.1%/66k (auto)   claude-qwen4-35b-local • medium`
fn extract_token_counter_footer_model(line: &str) -> Option<&str> {
    let trimmed = line.trim();
    let has_stats = (trimmed.contains('↑') && trimmed.contains('↓')) || trimmed.contains("%/");
    if !has_stats {
        return None;
    }
    let right_col = rsplit_multi_space_column(trimmed)?;
    let before_bullet = right_col
        .split_once(" • ")
        .map_or(right_col, |(model, _effort)| model)
        .trim();
    let without_provider_parens = strip_leading_parenthesized_tag(before_bullet);
    (!without_provider_parens.is_empty()).then_some(without_provider_parens)
}

/// Matches status bars ending in `Ctrl+.:shortcuts` when a non-keybind model badge precedes it.
fn extract_shortcuts_footer_model(line: &str) -> Option<&str> {
    let trimmed = line.trim();
    if !trimmed.to_ascii_lowercase().contains("ctrl+.:shortcuts") {
        return None;
    }
    let first = if trimmed.contains('│') {
        trimmed.split('│').next()?.trim()
    } else {
        trimmed.split("   ").next()?.trim()
    };
    if first.is_empty() || first.contains(':') {
        return None;
    }
    let cleaned = trim_leading_decorations(first);
    (!cleaned.is_empty()).then_some(cleaned)
}

fn rsplit_multi_space_column(s: &str) -> Option<&str> {
    let bytes = s.as_bytes();
    let mut i = bytes.len();
    while i >= 2 {
        if bytes[i - 1] == b' ' && bytes[i - 2] == b' ' {
            let right = s[i..].trim();
            if !right.is_empty() {
                return Some(right);
            }
        }
        i -= 1;
    }
    None
}

fn strip_leading_parenthesized_tag(s: &str) -> &str {
    let trimmed = s.trim();
    if let Some(rest) = trimmed.strip_prefix('(') {
        if let Some((_, after)) = rest.split_once(") ") {
            let after = after.trim();
            if !after.is_empty() {
                return after;
            }
        }
    }
    trimmed
}

fn trim_leading_decorations(s: &str) -> &str {
    s.trim_start_matches(|ch: char| {
        ch.is_whitespace()
            || matches!(
                ch,
                '●' | '○' | '◆' | '◇' | '▪' | '▫' | '›' | '❯' | '⟩' | '•'
            )
    })
    .trim_end()
}

/// Normalize and validate an extracted model string, stripping redundant vendor
/// prefixes that are already conveyed by `$logo` in the sidebar, and homogenizing
/// all model labels to lowercase `<name> [<version>] [(<effort>)]` display format.
pub fn normalize_detected_model(agent: Option<Agent>, raw: &str) -> Option<String> {
    let collapsed = raw.split_whitespace().collect::<Vec<_>>().join(" ");
    let trimmed = collapsed
        .trim_matches(|ch: char| ch.is_whitespace() || matches!(ch, '"' | '\'' | '`'))
        .trim();
    if !is_plausible_model_label(trimmed) {
        return None;
    }

    let stripped = strip_redundant_vendor_prefix(agent, trimmed);
    let base = if is_plausible_model_label(stripped) {
        stripped
    } else {
        trimmed
    };

    let homogenized = homogenize_model_label(agent, base);
    if !is_plausible_model_label(&homogenized)
        || homogenized.chars().count() > MAX_MODEL_LABEL_CHARS
    {
        return None;
    }
    Some(homogenized)
}

fn strip_redundant_vendor_prefix<'a>(agent: Option<Agent>, label: &'a str) -> &'a str {
    let mut current = label;
    for slash_prefix in [
        "anthropic/",
        "openai/",
        "google/",
        "xai/",
        "kimi-code/",
        "moonshot/",
        "ollama/",
        "meta/",
    ] {
        if let Some(rest) = strip_prefix_ignore_ascii_case(current, slash_prefix) {
            let rest = rest.trim();
            if !rest.is_empty() {
                current = rest;
                break;
            }
        }
    }

    // `claude-` is used both by Anthropic and as a gateway prefix in Pi/shunt routes.
    for gateway_prefix in ["claude-", "claude "] {
        if let Some(rest) = strip_prefix_ignore_ascii_case(current, gateway_prefix) {
            let rest = rest.trim();
            if !rest.is_empty() {
                current = rest;
                break;
            }
        }
    }

    let prefixes: &[&str] = match agent {
        Some(Agent::Antigravity | Agent::Gemini) => &["gemini ", "gemini-"],
        Some(Agent::Muse) => &["muse-", "muse "],
        Some(Agent::Kimi) => &["kimi-", "kimi "],
        _ => &[],
    };
    for prefix in prefixes {
        if let Some(rest) = strip_prefix_ignore_ascii_case(current, prefix) {
            let rest = rest.trim();
            if !rest.is_empty() {
                return rest;
            }
        }
    }
    current
}

fn homogenize_model_label(agent: Option<Agent>, label: &str) -> String {
    let lower = label.to_ascii_lowercase();
    let mut body = lower.trim();
    let mut effort: Option<String> = None;

    // Extract trailing parenthesized effort badge, e.g. `neon (high)`.
    if let Some(without_close) = body.strip_suffix(')') {
        if let Some((prefix, inner)) = without_close.rsplit_once('(') {
            let inner = inner.trim();
            if is_effort_badge(inner) && !prefix.trim().is_empty() {
                effort = Some(inner.to_string());
                body = prefix.trim();
            }
        }
    }

    let mut tokens: Vec<String> = body
        .split(|ch: char| ch.is_whitespace() || ch == '-')
        .filter(|tok| !tok.is_empty())
        .map(str::to_string)
        .collect();

    if effort.is_none()
        && tokens.len() >= 2
        && tokens
            .last()
            .is_some_and(|last| is_effort_badge(last.as_str()))
    {
        effort = tokens.pop();
    }

    // Drop trailing 8-digit snapshot dates such as `20241022` or `20250514`.
    if tokens.len() >= 2
        && tokens
            .last()
            .is_some_and(|last| is_eight_digit_date(last.as_str()))
    {
        tokens.pop();
    }

    // On Codex, drop leading `gpt` only when a distinct alphabetic model name follows
    // (e.g. `gpt 6.3 astra` -> `6.3 astra` -> `astra 6.3`, while `gpt 5.4` and
    // `gpt 5.3 codex` keep `gpt`).
    if matches!(agent, Some(Agent::Codex))
        && tokens.first().map(String::as_str) == Some("gpt")
        && tokens[1..]
            .iter()
            .any(|tok| is_distinct_model_word(tok.as_str()))
    {
        tokens.remove(0);
    }

    // Collapse adjacent short integer tokens into a dotted version (`fable 5 2` -> `fable 5.2`).
    let mut merged: Vec<String> = Vec::with_capacity(tokens.len());
    let mut idx = 0usize;
    while idx < tokens.len() {
        if idx + 1 < tokens.len()
            && is_short_integer_token(&tokens[idx])
            && is_short_integer_token(&tokens[idx + 1])
        {
            merged.push(format!("{}.{}", tokens[idx], tokens[idx + 1]));
            idx += 2;
        } else {
            merged.push(tokens[idx].clone());
            idx += 1;
        }
    }

    // Homogenize `<version> <name>` (e.g. `6.3 astra`, `4 neon`, `3.5 sonnet`) to `<name> <version>`.
    if merged.len() >= 2
        && is_numeric_version_token(&merged[0])
        && is_distinct_model_word(&merged[1])
    {
        merged.swap(0, 1);
    }

    let mut out = merged.join(" ");
    if let Some(effort) = effort {
        if !out.is_empty() {
            out.push_str(" (");
            out.push_str(&effort);
            out.push(')');
        }
    }
    out
}

fn is_short_integer_token(token: &str) -> bool {
    (1..=2).contains(&token.len()) && token.bytes().all(|byte| byte.is_ascii_digit())
}

fn is_eight_digit_date(token: &str) -> bool {
    token.len() == 8 && token.starts_with("20") && token.bytes().all(|byte| byte.is_ascii_digit())
}

fn is_numeric_version_token(token: &str) -> bool {
    !token.is_empty()
        && token.bytes().any(|byte| byte.is_ascii_digit())
        && token
            .bytes()
            .all(|byte| byte.is_ascii_digit() || byte == b'.')
        && !token.starts_with('.')
        && !token.ends_with('.')
}

fn is_distinct_model_word(token: &str) -> bool {
    token.len() >= 2
        && token.chars().all(|ch| ch.is_ascii_alphabetic())
        && !matches!(
            token,
            "mini" | "nano" | "pro" | "flash" | "lite" | "ultra" | "turbo" | "codex"
        )
}

fn strip_prefix_ignore_ascii_case<'a>(s: &'a str, prefix: &str) -> Option<&'a str> {
    if s.len() >= prefix.len()
        && s.is_char_boundary(prefix.len())
        && s[..prefix.len()].eq_ignore_ascii_case(prefix)
    {
        Some(&s[prefix.len()..])
    } else {
        None
    }
}

fn is_plausible_model_label(candidate: &str) -> bool {
    if candidate.is_empty() || candidate.chars().count() > MAX_MODEL_LABEL_CHARS {
        return false;
    }
    if candidate == "~"
        || candidate.starts_with("~/")
        || candidate.starts_with('/')
        || candidate.starts_with("./")
        || candidate.starts_with("../")
        || candidate.starts_with('-')
    {
        return false;
    }
    if !candidate.chars().any(|ch| ch.is_ascii_alphabetic()) {
        return false;
    }
    if candidate.chars().any(char::is_control) {
        return false;
    }

    let lower = candidate.to_ascii_lowercase();
    const REJECTED_SUBSTRINGS: &[&str] = &[
        "esc to ",
        "esc:",
        "ctrl+",
        "ctrl-",
        "shift+",
        "alt+",
        "for shortcuts",
        ":shortcuts",
        "select model",
        "enter to ",
        "↵ confirm",
        "↑↓ select",
        "↑/↓",
        "? for",
        "waiting for ",
        "do you want to ",
        "run this command",
    ];
    !REJECTED_SUBSTRINGS
        .iter()
        .any(|needle| lower.contains(needle))
}

fn extract_model_flag_from_tokens<'a, I>(tokens: I) -> Option<String>
where
    I: IntoIterator<Item = &'a str>,
{
    let mut iter = tokens.into_iter();
    while let Some(token) = iter.next() {
        if token == "--" {
            break;
        }
        if matches!(token, "-m" | "--model") {
            if let Some(value) = iter.next() {
                let cleaned = value.trim_matches(['"', '\'']);
                if !cleaned.is_empty() && !cleaned.starts_with('-') {
                    return Some(cleaned.to_string());
                }
            }
            continue;
        }
        if let Some(value) = token
            .strip_prefix("--model=")
            .or_else(|| token.strip_prefix("-m="))
        {
            let cleaned = value.trim_matches(['"', '\'']);
            if !cleaned.is_empty() && !cleaned.starts_with('-') {
                return Some(cleaned.to_string());
            }
        }
    }
    None
}

fn split_shell_words(command: &str) -> Vec<String> {
    let mut words = Vec::new();
    let mut current = String::new();
    let mut quote: Option<char> = None;
    let mut chars = command.chars().peekable();
    while let Some(ch) = chars.next() {
        match quote {
            Some(q) if ch == q => {
                quote = None;
            }
            Some(_) => {
                if ch == '\\' {
                    if let Some(&next) = chars.peek() {
                        if next == '"' || next == '\\' {
                            current.push(next);
                            chars.next();
                            continue;
                        }
                    }
                }
                current.push(ch);
            }
            None => match ch {
                '\'' | '"' => {
                    quote = Some(ch);
                }
                '\\' => {
                    if let Some(next) = chars.next() {
                        current.push(next);
                    }
                }
                c if c.is_whitespace() || matches!(c, ';' | '&' | '|') => {
                    if !current.is_empty() {
                        words.push(std::mem::take(&mut current));
                    }
                }
                _ => current.push(ch),
            },
        }
    }
    if !current.is_empty() {
        words.push(current);
    }
    words
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detects_progress_bar_statusline_models_and_strips_redundant_vendor() {
        let claude_screen = "❯ \n────────────────────\n  opus 5.5  ━──────┄ 13% 136k  $6.1\n";
        assert_eq!(
            detect_model_from_screen(Agent::Claude, claude_screen).as_deref(),
            Some("opus 5.5")
        );

        let agy_screen = "❯ \n────────────────────\ngemini carbon (medium)  ━━━────┄ 45% 481k\n";
        assert_eq!(
            detect_model_from_screen(Agent::Antigravity, agy_screen).as_deref(),
            Some("carbon (medium)")
        );

        let full_statusline = " herdr (feat/ui) │ claude-sonnet-4-6  ━━━━──── 50% 100k │ $1.2";
        assert_eq!(
            detect_model_from_screen(Agent::Claude, full_statusline).as_deref(),
            Some("sonnet 4.6")
        );

        let dot_prefixed_statusline = "deskpad  · 4 Neon (High)  ░░░░░░░░░░░░ 0% 0  · 5h 92%\n";
        assert_eq!(
            detect_model_from_screen(Agent::Antigravity, dot_prefixed_statusline).as_deref(),
            Some("neon 4 (high)")
        );
    }

    #[test]
    fn detects_middle_dot_footer_models_for_codex_and_muse() {
        let codex_screen =
            "› Ask anything\n\n  GPT-6.2 Astra xhigh · ~/repos/research/blue-economy · Critique RA pilot\n";
        assert_eq!(
            detect_model_from_screen(Agent::Codex, codex_screen).as_deref(),
            Some("astra 6.2 (xhigh)")
        );

        let codex_context_screen =
            "› Ask Codex to do anything\n\n  deskpad · GPT-6.3-Astra xhigh · Context 78% used · feat/ipad-dashboard · Main [default]\n  ← for agents · ? for shortcuts\n";
        assert_eq!(
            detect_model_from_screen(Agent::Codex, codex_context_screen).as_deref(),
            Some("astra 6.3 (xhigh)")
        );

        let muse_screen =
            "⟩ \n  muse-wonder-full-1.0 · max · ~/.herdr/worktrees/fiscal-ballast/exp · YOLO\n";
        assert_eq!(
            detect_model_from_screen(Agent::Muse, muse_screen).as_deref(),
            Some("wonder full 1.0")
        );
    }

    #[test]
    fn detects_native_mode_model_effort_footer() {
        let agy_idle = ">\n────────────\n? for shortcuts                                    auto · Gemini Neon · medium\n";
        assert_eq!(
            detect_model_from_screen(Agent::Antigravity, agy_idle).as_deref(),
            Some("neon (medium)")
        );

        let agy_typing = "> 1\n────────────\n                                                   auto · Gemini Neon · medium\n";
        assert_eq!(
            detect_model_from_screen(Agent::Antigravity, agy_typing).as_deref(),
            Some("neon (medium)")
        );
    }

    #[test]
    fn detects_token_counter_footer_models_for_pi() {
        let pi_screen =
            "↑186k ↓238k R6.9M W495k CH99.6% 91.1%/66k (auto)   claude-qwen4-35b-local • medium\n";
        assert_eq!(
            detect_model_from_screen(Agent::Pi, pi_screen).as_deref(),
            Some("qwen4 35b local")
        );
    }

    #[test]
    fn ignores_approval_dialogs_and_shortcut_hints_without_model_footer() {
        let dialog = "Run this command?\n  1. Yes\n  2. No\nEsc to cancel · Enter to confirm\n";
        assert_eq!(detect_model_from_screen(Agent::Claude, dialog), None);

        let grok_hints = "1/3:select │ Ctrl+o:yolo │ Ctrl+c:cancel\n";
        assert_eq!(detect_model_from_screen(Agent::Grok, grok_hints), None);
    }

    #[test]
    fn detects_model_from_direct_and_shell_wrapped_argv() {
        let direct = vec![
            "codex".to_string(),
            "-m".to_string(),
            "gpt-5.4".to_string(),
            "--full-auto".to_string(),
        ];
        assert_eq!(
            detect_model_from_argv(Some(Agent::Codex), &direct).as_deref(),
            Some("gpt 5.4")
        );

        let codex_generic_suffix = vec![
            "codex".to_string(),
            "-m".to_string(),
            "gpt-5.3-codex".to_string(),
        ];
        assert_eq!(
            detect_model_from_argv(Some(Agent::Codex), &codex_generic_suffix).as_deref(),
            Some("gpt 5.3 codex")
        );

        let agy_slug = vec!["agy".to_string(), "--model=gemini-4-neon-high".to_string()];
        assert_eq!(
            detect_model_from_argv(Some(Agent::Antigravity), &agy_slug).as_deref(),
            Some("neon 4 (high)")
        );

        let dated_claude = vec![
            "claude".to_string(),
            "--model".to_string(),
            "claude-3-5-sonnet-20241022".to_string(),
        ];
        assert_eq!(
            detect_model_from_argv(Some(Agent::Claude), &dated_claude).as_deref(),
            Some("sonnet 3.5")
        );

        let shell_wrapped = vec![
            "/bin/zsh".to_string(),
            "-lc".to_string(),
            "exec kimi --model 'kimi-code/k3.1-pro' --yolo".to_string(),
        ];
        assert_eq!(
            detect_model_from_argv(Some(Agent::Kimi), &shell_wrapped).as_deref(),
            Some("k3.1 pro")
        );
    }
}
