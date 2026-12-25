// Adapted from Parley's `examples/editor/src/accessibility.rs` (v0.14.0), which is where
// Parley keeps its AccessKit integration, meant to be copied.
// Copyright 2026 the Parley Authors
// SPDX-License-Identifier: Apache-2.0 OR MIT

//! AccessKit text runs for a Parley layout.

use std::collections::HashMap;

use accesskit::{Node, NodeId, Rect, Role, TextDirection};
use parley::editing::Cursor;
use parley::layout::{Affinity, Cluster, ClusterPath, Layout, LineMetrics, Run};
use parley::style::Brush;

use crate::Point;

/// AccessKit's `word_starts` are `u8`s, so a run can't describe more characters than this.
const MAX_CHARACTERS_PER_RUN: usize = u8::MAX as usize + 1;

/// The runs of a layout, in text order.
pub(super) struct TextRuns {
    runs: Vec<TextRun>,
    /// The run and character of each cluster.
    positions: HashMap<ClusterPath, (usize, usize)>,
}

struct TextRun {
    node: Node,
    line: usize,
    /// The path of the first cluster.
    start: ClusterPath,
}

#[derive(Default)]
struct Characters {
    text: String,
    lengths: Vec<u8>,
    positions: Vec<f32>,
    widths: Vec<f32>,
    word_starts: Vec<u8>,
    advance: f32,
}

impl TextRuns {
    /// `text` is what `layout` was built from, and `origin` is where the layout starts in the
    /// coordinates of the tree.
    pub(super) fn new<B: Brush>(text: &str, layout: &Layout<B>, origin: Point<f64>) -> Self {
        let mut out = Self {
            runs: Vec::new(),
            positions: HashMap::new(),
        };
        for (line_index, line) in layout.lines().enumerate() {
            let metrics = line.metrics();
            // Runs come left to right; they are wanted in text order.
            let mut runs = Vec::with_capacity(line.len());
            let mut offset = metrics.offset;
            for run in line.runs() {
                let advance = run.advance();
                runs.push((run, offset));
                offset += advance;
            }
            runs.sort_by_key(|(run, _)| run.text_range().start);

            // The line of an empty layout has no runs, but AccessKit needs a text run to put
            // the caret in.
            if layout.text_len() == 0 {
                let mut node = Node::new(Role::TextRun);
                node.set_text_direction(direction(layout.is_rtl()));
                finish(
                    &mut node,
                    origin,
                    metrics,
                    metrics.offset,
                    Characters::default(),
                );
                out.runs.push(TextRun {
                    node,
                    line: line_index,
                    start: ClusterPath::new(line_index as u32, 0, 0),
                });
            }

            for (run, run_offset) in runs {
                let mut start = run_start_path(line_index, &run);
                if run.is_empty() {
                    out.positions.insert(start, (out.runs.len(), 0));
                }
                let mut characters = Characters::default();
                let mut span_offset = 0.0;
                let mut style = None;
                for cluster in run.clusters() {
                    if style.is_some_and(|style| style != cluster.style_index())
                        || characters.lengths.len() >= MAX_CHARACTERS_PER_RUN
                    {
                        let advance = characters.advance;
                        out.push(
                            &run,
                            line_index,
                            start,
                            origin,
                            metrics,
                            run_offset + span_offset,
                            std::mem::take(&mut characters),
                        );
                        span_offset += advance;
                        start = cluster.path();
                    }
                    style = Some(cluster.style_index());
                    let cluster_text = &text[cluster.text_range()];
                    if cluster.is_word_boundary() && !cluster.is_space_or_nbsp() {
                        characters.word_starts.push(characters.lengths.len() as u8);
                    }
                    out.positions
                        .insert(cluster.path(), (out.runs.len(), characters.lengths.len()));
                    characters.text.push_str(cluster_text);
                    characters.lengths.push(cluster_text.len() as u8);
                    characters.positions.push(characters.advance);
                    characters.widths.push(cluster.advance());
                    characters.advance += cluster.advance();
                }
                out.push(
                    &run,
                    line_index,
                    start,
                    origin,
                    metrics,
                    run_offset + span_offset,
                    characters,
                );
            }
        }
        out
    }

    #[allow(clippy::too_many_arguments, reason = "the parts of one run")]
    fn push<B: Brush>(
        &mut self,
        run: &Run<'_, B>,
        line: usize,
        start: ClusterPath,
        origin: Point<f64>,
        metrics: &LineMetrics,
        offset: f32,
        characters: Characters,
    ) {
        let mut node = Node::new(Role::TextRun);
        node.set_text_direction(direction(run.is_rtl()));
        finish(&mut node, origin, metrics, offset, characters);
        self.runs.push(TextRun { node, line, start });
    }

    pub(super) fn len(&self) -> usize {
        self.runs.len()
    }

    /// The nodes, linked along their lines, given the id of each.
    pub(super) fn into_nodes(self, ids: &[NodeId]) -> impl Iterator<Item = Node> {
        let lines: Vec<usize> = self.runs.iter().map(|run| run.line).collect();
        self.runs.into_iter().enumerate().map(move |(index, run)| {
            let mut node = run.node;
            if index > 0 && lines[index - 1] == run.line {
                node.set_previous_on_line(ids[index - 1]);
            }
            if lines.get(index + 1) == Some(&run.line) {
                node.set_next_on_line(ids[index + 1]);
            }
            node
        })
    }

    /// The run and character at a byte offset of the text.
    pub(super) fn position<B: Brush>(
        &self,
        byte: usize,
        layout: &Layout<B>,
    ) -> Option<(usize, usize)> {
        if layout.text_len() == 0 {
            return Some((0, 0));
        }
        let cursor = Cursor::from_byte_index(layout, byte, Affinity::Downstream);
        // The downstream cluster, except at the end of the text, which is after the upstream
        // one.
        let (after, path) = cursor
            .downstream_cluster(layout)
            .map(|cluster| (0, cluster.path()))
            .or_else(|| {
                cursor
                    .upstream_cluster(layout)
                    .map(|cluster| (1, cluster.path()))
            })?;
        // Text ending with a line break has an empty line after it, where the caret is.
        if cursor.index() == layout.text_len() && ends_with_hard_line_break(layout) {
            let line_index = path.line_index() + 1;
            let run = layout.get(line_index)?.runs().next()?;
            let &(index, _) = self.positions.get(&run_start_path(line_index, &run))?;
            return Some((index, 0));
        }
        let &(index, character) = self.positions.get(&path)?;
        Some((index, character + after))
    }

    /// The byte offset of the text at a character of a run.
    pub(super) fn byte<B: Brush>(
        &self,
        run: usize,
        character: usize,
        layout: &Layout<B>,
    ) -> Option<usize> {
        if layout.text_len() == 0 {
            return Some(0);
        }
        let start = self.runs.get(run)?.start;
        let parley_run = start.run(layout)?;
        Some(
            parley_run
                .clusters()
                .skip_while(|cluster| cluster.path() != start)
                .nth(character)
                .map(|cluster| cluster.text_range().start)
                .unwrap_or_else(|| parley_run.text_range().end), // past the run's last character
        )
    }
}

fn direction(rtl: bool) -> TextDirection {
    if rtl {
        TextDirection::RightToLeft
    } else {
        TextDirection::LeftToRight
    }
}

fn ends_with_hard_line_break<B: Brush>(layout: &Layout<B>) -> bool {
    layout
        .text_len()
        .checked_sub(1)
        .and_then(|index| Cluster::from_byte_index(layout, index))
        .is_some_and(|cluster| cluster.is_hard_line_break())
}

/// The path of a run's first cluster. An empty run has no clusters, so it gets a path that no
/// cluster can have.
fn run_start_path<B: Brush>(line_index: usize, run: &Run<'_, B>) -> ClusterPath {
    run.clusters()
        .next()
        .map(|cluster| cluster.path())
        .unwrap_or_else(|| ClusterPath::new(line_index as u32, run.index() as u32, 0))
}

fn finish(
    node: &mut Node,
    origin: Point<f64>,
    metrics: &LineMetrics,
    offset: f32,
    characters: Characters,
) {
    node.set_bounds(Rect {
        x0: origin.x + f64::from(offset),
        y0: origin.y + f64::from(metrics.content_block_min_coord),
        x1: origin.x + f64::from(offset + characters.advance),
        y1: origin.y + f64::from(metrics.content_block_max_coord),
    });
    node.set_value(characters.text);
    node.set_character_lengths(characters.lengths);
    node.set_character_positions(characters.positions);
    node.set_character_widths(characters.widths);
    node.set_word_starts(characters.word_starts);
}
