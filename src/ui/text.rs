use unicode_width::{UnicodeWidthChar, UnicodeWidthStr};

pub(crate) fn display_width(text: &str) -> usize {
    UnicodeWidthStr::width(text)
}

pub(crate) fn display_width_u16(text: &str) -> u16 {
    display_width(text).min(u16::MAX as usize) as u16
}

pub(crate) fn truncate_end(text: &str, max_width: usize) -> String {
    if display_width(text) <= max_width {
        return text.to_string();
    }
    if max_width == 0 {
        return String::new();
    }
    if max_width == 1 {
        return "…".to_string();
    }

    let prefix = take_prefix_width(text, max_width.saturating_sub(1));
    format!("{prefix}…")
}

pub(crate) fn middle_elide(text: &str, max_width: usize) -> String {
    if display_width(text) <= max_width {
        return text.to_string();
    }
    if max_width <= 1 {
        return "…".to_string();
    }

    let content_width = max_width.saturating_sub(1);
    let left_width = content_width / 2;
    let right_width = content_width.saturating_sub(left_width);
    let prefix = take_prefix_width(text, left_width);
    let suffix = take_suffix_width(text, right_width);
    format!("{prefix}…{suffix}")
}

/// Shrink a segmented label (`bending-spoons`, `scoring_in_the_dark`) by
/// collapsing its trailing segments to single characters, tail first, so the
/// leading segment that actually distinguishes the label survives longest.
/// Falls back to an end ellipsis once every trailing segment is an initial.
pub(crate) fn abbreviate_segments(text: &str, max_width: usize) -> String {
    if display_width(text) <= max_width {
        return text.to_string();
    }

    let mut segments = Vec::new();
    let mut delimiters = Vec::new();
    let mut current = String::new();
    for ch in text.chars() {
        if matches!(ch, '-' | '_') {
            segments.push(current);
            delimiters.push(ch);
            current = String::new();
        } else {
            current.push(ch);
        }
    }
    segments.push(current);
    if segments.len() < 2 {
        return truncate_end(text, max_width);
    }

    let join = |segments: &[String]| {
        let mut joined = String::new();
        for (index, segment) in segments.iter().enumerate() {
            if index > 0 {
                joined.push(delimiters[index - 1]);
            }
            joined.push_str(segment);
        }
        joined
    };

    // Collapse trailing segments to their initial, right to left, keeping the
    // head segment intact for as long as possible.
    for index in (1..segments.len()).rev() {
        let Some(initial) = segments[index].chars().next() else {
            continue;
        };
        segments[index] = initial.to_string();
        let candidate = join(&segments);
        if display_width(&candidate) <= max_width {
            return candidate;
        }
    }

    // Every tail segment is an initial and it still does not fit: spend what is
    // left on the head segment rather than dropping the tail markers.
    let tail_width = display_width(&join(&segments)).saturating_sub(display_width(&segments[0]));
    let head_budget = max_width.saturating_sub(tail_width);
    if head_budget < 2 {
        return truncate_end(&join(&segments), max_width);
    }
    segments[0] = truncate_end(&segments[0], head_budget);
    join(&segments)
}

fn take_prefix_width(text: &str, max_width: usize) -> String {
    let mut output = String::new();
    let mut width = 0usize;
    for ch in text.chars() {
        let ch_width = UnicodeWidthChar::width(ch).unwrap_or(0);
        if width + ch_width > max_width {
            break;
        }
        output.push(ch);
        width += ch_width;
    }
    output
}

fn take_suffix_width(text: &str, max_width: usize) -> String {
    let mut output = Vec::new();
    let mut width = 0usize;
    for ch in text.chars().rev() {
        let ch_width = UnicodeWidthChar::width(ch).unwrap_or(0);
        if width + ch_width > max_width {
            break;
        }
        output.push(ch);
        width += ch_width;
    }
    output.into_iter().rev().collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn truncate_end_uses_display_width() {
        let text = truncate_end("提交 herdr 的反馈", 16);

        assert_eq!(text, "提交 herdr 的反…");
        assert!(display_width(&text) <= 16);
    }

    #[test]
    fn middle_elide_uses_display_width() {
        let text = middle_elide("重构用户认证模块并迁移到统一登录服务", 12);

        assert!(text.contains('…'));
        assert!(display_width(&text) <= 12);
    }

    #[test]
    fn abbreviate_segments_collapses_the_tail_before_the_head() {
        assert_eq!(abbreviate_segments("bending-spoons", 14), "bending-spoons");
        assert_eq!(abbreviate_segments("bending-spoons", 10), "bending-s");
        assert_eq!(
            abbreviate_segments("scoring-in-the-dark", 14),
            "scoring-in-t-d"
        );
        assert_eq!(abbreviate_segments("scoring-in-the-dark", 10), "sco…-i-t-d");
        assert_eq!(
            abbreviate_segments("scoring_in_the_dark", 14),
            "scoring_in_t_d"
        );
    }

    #[test]
    fn abbreviate_segments_falls_back_when_there_is_nothing_to_collapse() {
        assert_eq!(abbreviate_segments("disputatio", 8), "disputa…");
        assert_eq!(abbreviate_segments("scoring-in-the-dark", 4), "sco…");
        assert_eq!(abbreviate_segments("scoring-in-the-dark", 1), "…");
        assert_eq!(abbreviate_segments("scoring-in-the-dark", 0), "");
    }

    #[test]
    fn abbreviate_segments_never_exceeds_the_budget_on_wide_characters() {
        for width in 0..24 {
            let text = abbreviate_segments("重构用户-认证模块-统一登录", width);
            assert!(display_width(&text) <= width, "width {width}: {text}");
        }
    }
}
