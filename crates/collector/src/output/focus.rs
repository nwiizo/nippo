//! メッセージの時刻から集中ブロックとプロジェクトの切り替えを数える。

use chrono::{DateTime, Utc};
use serde::Serialize;

use crate::session::RawSession;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize)]
pub(crate) struct FocusStats {
    pub(crate) context_switches: usize,
    pub(crate) longest_focus_minutes: i64,
    pub(crate) focus_blocks: usize,
}

struct FocusEvent<'a> {
    timestamp: DateTime<Utc>,
    session_id: &'a str,
}

struct FocusInterval<'a> {
    start: DateTime<Utc>,
    end: DateTime<Utc>,
    project: &'a str,
    session_id: &'a str,
}

pub(super) struct FocusCalculation {
    pub(super) stats: FocusStats,
    pub(super) main_work_window: Option<(DateTime<Utc>, DateTime<Utc>)>,
}

/// Aggregate uninterrupted work blocks and context switches.
///
/// - Focus blocks and the main work window are detected from individual
///   message timestamps (event-based). Splitting on events instead of on
///   whole-session ranges lets a single long-running session with internal
///   idle gaps show up as multiple focus blocks, so a background session
///   that stays open all day does not silently pin the "longest block" to
///   the full day.
/// - Context switches stay session-based. Every parallel session generates
///   its own timestamp stream, so counting switches per interleaved event
///   would explode with the number of parallel sessions. Session-boundary
///   counting keeps the metric interpretable across single- and
///   multi-source setups.
///
/// A gap of 30 minutes or more starts a new block (or ends a session's
/// contribution to switch counting).
pub(super) fn compute_focus(sessions: &[RawSession]) -> FocusCalculation {
    let (events, intervals) = collect_focus_inputs(sessions);
    let main_work_window = compute_focus_blocks(&events);
    let (focus_blocks, longest_window) = match main_work_window {
        Some(window) => (count_focus_blocks(&events), window),
        None => {
            return FocusCalculation {
                stats: FocusStats::default(),
                main_work_window: None,
            };
        }
    };
    let context_switches = count_context_switches(&intervals);

    FocusCalculation {
        stats: FocusStats {
            context_switches,
            longest_focus_minutes: (longest_window.1 - longest_window.0).num_minutes(),
            focus_blocks,
        },
        main_work_window: Some(longest_window),
    }
}

fn collect_focus_inputs<'a>(
    sessions: &'a [RawSession],
) -> (Vec<FocusEvent<'a>>, Vec<FocusInterval<'a>>) {
    let mut events: Vec<FocusEvent<'a>> = Vec::new();
    let mut intervals: Vec<FocusInterval<'a>> = Vec::new();

    for session in sessions {
        let Some(timestamps) = parsed_timestamps(session) else {
            continue;
        };
        let (Some(&start), Some(&end)) = (timestamps.iter().min(), timestamps.iter().max()) else {
            continue;
        };
        intervals.push(FocusInterval {
            start,
            end,
            project: &session.project,
            session_id: &session.session_id,
        });
        for timestamp in timestamps {
            events.push(FocusEvent {
                timestamp,
                session_id: &session.session_id,
            });
        }
    }

    events.sort_by(|left, right| {
        left.timestamp
            .cmp(&right.timestamp)
            .then_with(|| left.session_id.cmp(right.session_id))
    });
    intervals.sort_by(|left, right| {
        left.start
            .cmp(&right.start)
            .then_with(|| left.session_id.cmp(right.session_id))
    });

    (events, intervals)
}

fn compute_focus_blocks(events: &[FocusEvent<'_>]) -> Option<(DateTime<Utc>, DateTime<Utc>)> {
    let first = events.first()?;
    let mut block_start = first.timestamp;
    let mut block_end = first.timestamp;
    let mut longest_window = (block_start, block_end);
    for event in events.iter().skip(1) {
        let gap = event.timestamp - block_end;
        if gap < chrono::Duration::minutes(30) {
            if event.timestamp > block_end {
                block_end = event.timestamp;
            }
        } else {
            if block_end - block_start > longest_window.1 - longest_window.0 {
                longest_window = (block_start, block_end);
            }
            block_start = event.timestamp;
            block_end = event.timestamp;
        }
    }
    if block_end - block_start > longest_window.1 - longest_window.0 {
        longest_window = (block_start, block_end);
    }
    Some(longest_window)
}

fn count_focus_blocks(events: &[FocusEvent<'_>]) -> usize {
    if events.is_empty() {
        return 0;
    }
    let mut blocks = 1usize;
    let mut previous = events[0].timestamp;
    for event in events.iter().skip(1) {
        if event.timestamp - previous >= chrono::Duration::minutes(30) {
            blocks += 1;
        }
        if event.timestamp > previous {
            previous = event.timestamp;
        }
    }
    blocks
}

fn count_context_switches(intervals: &[FocusInterval<'_>]) -> usize {
    let mut context_switches = 0usize;
    let mut previous: Option<&FocusInterval<'_>> = None;
    let mut block_end: Option<DateTime<Utc>> = None;

    for interval in intervals {
        if let (Some(prev), Some(prev_end)) = (previous, block_end) {
            let gap = interval.start - prev_end;
            if gap < chrono::Duration::minutes(30) && interval.project != prev.project {
                context_switches += 1;
            }
        }
        block_end = Some(match block_end {
            Some(existing) if existing > interval.end => existing,
            _ => interval.end,
        });
        previous = Some(interval);
    }

    context_switches
}

pub(super) fn parsed_session_range(session: &RawSession) -> Option<(DateTime<Utc>, DateTime<Utc>)> {
    let timestamps = parsed_timestamps(session)?;
    Some((*timestamps.iter().min()?, *timestamps.iter().max()?))
}

/// All message times of a session. A session with any unparseable timestamp is
/// excluded from focus aggregation; mixing partial ranges would distort gaps
/// and switches.
fn parsed_timestamps(session: &RawSession) -> Option<Vec<DateTime<Utc>>> {
    session
        .user_entries
        .iter()
        .map(|entry| entry.timestamp.as_str())
        .chain(
            session
                .assistant_entries
                .iter()
                .map(|entry| entry.timestamp.as_str()),
        )
        .map(|timestamp| {
            DateTime::parse_from_rfc3339(timestamp)
                .ok()
                .map(|parsed| parsed.with_timezone(&Utc))
        })
        .collect()
}
