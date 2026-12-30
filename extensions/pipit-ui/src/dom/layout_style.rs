//! Mapping [`ComputedStyle`] 1:1 into `taffy::Style` with percentage-aware `calc()` handles.

use pipit_css::{
    AlignContent, AlignItems, AlignSelf, BoxSizing, CalcExpr, ComputedStyle, Dimension, Display,
    FlexDirection, FlexWrap, GridAutoFlow, GridPlacement, GridTrack, JustifyContent, LengthUnit,
    Overflow, Position, StyleContext,
};
use taffy::{
    Dimension as TD, LengthPercentage as TLP, LengthPercentageAuto as TLPA, Rect as TRect,
    Size as TSize, Style as TStyle, TrackSizingFunction,
};

pub(in crate::dom) fn encode_calc_handle(arena: &mut Vec<CalcExpr>, expr: &CalcExpr) -> *const () {
    let idx = arena.len();
    arena.push(expr.clone());
    // Taffy's CompactLength::calc requires non-null with low 3 tag bits zero.
    ((idx + 1) << 3) as *const ()
}

pub(in crate::dom) fn decode_calc_index(ptr: *const ()) -> Option<usize> {
    let raw = ptr as usize;
    (raw >= 8).then_some((raw >> 3) - 1)
}

pub(in crate::dom) fn to_taffy_style(
    s: &ComputedStyle,
    ctx: &StyleContext,
    calc_arena: &mut Vec<CalcExpr>,
) -> TStyle {
    TStyle {
        display: match s.display {
            Display::Flex | Display::Block => taffy::Display::Flex,
            Display::Grid => taffy::Display::Grid,
            Display::None => taffy::Display::None,
        },
        box_sizing: match s.box_sizing {
            BoxSizing::BorderBox => taffy::BoxSizing::BorderBox,
            BoxSizing::ContentBox => taffy::BoxSizing::ContentBox,
        },
        overflow: taffy::Point {
            x: map_overflow(s.overflow.x),
            y: map_overflow(s.overflow.y),
        },
        position: match s.position {
            Position::Relative => taffy::Position::Relative,
            Position::Absolute => taffy::Position::Absolute,
        },
        inset: TRect {
            top: map_lpa(&s.top, ctx, calc_arena),
            right: map_lpa(&s.right, ctx, calc_arena),
            bottom: map_lpa(&s.bottom, ctx, calc_arena),
            left: map_lpa(&s.left, ctx, calc_arena),
        },
        size: TSize {
            width: map_dim(&s.width, ctx, calc_arena),
            height: map_dim(&s.height, ctx, calc_arena),
        },
        min_size: TSize {
            width: map_lpa(&s.min_width, ctx, calc_arena),
            height: map_lpa(&s.min_height, ctx, calc_arena),
        },
        max_size: TSize {
            width: map_lpa(&s.max_width, ctx, calc_arena),
            height: map_lpa(&s.max_height, ctx, calc_arena),
        },
        aspect_ratio: s.aspect_ratio,
        margin: TRect {
            top: map_lpa(&s.margin[0], ctx, calc_arena),
            right: map_lpa(&s.margin[1], ctx, calc_arena),
            bottom: map_lpa(&s.margin[2], ctx, calc_arena),
            left: map_lpa(&s.margin[3], ctx, calc_arena),
        },
        padding: TRect {
            top: map_lp(&s.padding[0], ctx, calc_arena),
            right: map_lp(&s.padding[1], ctx, calc_arena),
            bottom: map_lp(&s.padding[2], ctx, calc_arena),
            left: map_lp(&s.padding[3], ctx, calc_arena),
        },
        border: TRect {
            top: TLP::length(s.border.top_width),
            right: TLP::length(s.border.right_width),
            bottom: TLP::length(s.border.bottom_width),
            left: TLP::length(s.border.left_width),
        },
        align_items: Some(map_align_items(s.align_items)),
        align_self: map_align_self(s.align_self),
        justify_items: Some(map_align_items(s.justify_items)),
        justify_self: map_align_self(s.justify_self),
        align_content: Some(map_align_content(s.align_content)),
        justify_content: Some(map_justify_content(s.justify_content)),
        gap: TSize {
            width: map_lp(&s.column_gap, ctx, calc_arena),
            height: map_lp(&s.row_gap, ctx, calc_arena),
        },
        flex_direction: if s.display == Display::Block {
            taffy::FlexDirection::Column
        } else {
            match s.flex_direction {
                FlexDirection::Row => taffy::FlexDirection::Row,
                FlexDirection::RowReverse => taffy::FlexDirection::RowReverse,
                FlexDirection::Column => taffy::FlexDirection::Column,
                FlexDirection::ColumnReverse => taffy::FlexDirection::ColumnReverse,
            }
        },
        flex_wrap: match s.flex_wrap {
            FlexWrap::NoWrap => taffy::FlexWrap::NoWrap,
            FlexWrap::Wrap => taffy::FlexWrap::Wrap,
            FlexWrap::WrapReverse => taffy::FlexWrap::WrapReverse,
        },
        flex_basis: map_dim(&s.flex_basis, ctx, calc_arena),
        flex_grow: s.flex_grow,
        flex_shrink: s.flex_shrink,
        grid_template_columns: s
            .grid_template_columns
            .iter()
            .map(|t| map_track(t, ctx).into())
            .collect(),
        grid_template_rows: s
            .grid_template_rows
            .iter()
            .map(|t| map_track(t, ctx).into())
            .collect(),
        grid_auto_columns: s
            .grid_auto_columns
            .iter()
            .map(|t| map_track(t, ctx))
            .collect(),
        grid_auto_rows: s.grid_auto_rows.iter().map(|t| map_track(t, ctx)).collect(),
        grid_auto_flow: match s.grid_auto_flow {
            GridAutoFlow::Row => taffy::GridAutoFlow::Row,
            GridAutoFlow::Column => taffy::GridAutoFlow::Column,
            GridAutoFlow::RowDense => taffy::GridAutoFlow::RowDense,
            GridAutoFlow::ColumnDense => taffy::GridAutoFlow::ColumnDense,
        },
        grid_column: map_placement(s.grid_column),
        grid_row: map_placement(s.grid_row),
        ..TStyle::default()
    }
}

fn map_dim(dim: &Dimension, ctx: &StyleContext, arena: &mut Vec<CalcExpr>) -> TD {
    match dim {
        Dimension::Auto => TD::auto(),
        Dimension::Length(l) if l.unit == LengthUnit::Percent => TD::percent(l.value / 100.0),
        Dimension::Length(l) => TD::length(ctx.resolve_length(*l, 0.0)),
        Dimension::Calc(expr) => TD::calc(encode_calc_handle(arena, expr)),
    }
}

fn map_lpa(dim: &Dimension, ctx: &StyleContext, arena: &mut Vec<CalcExpr>) -> TLPA {
    match dim {
        Dimension::Auto => TLPA::auto(),
        Dimension::Length(l) if l.unit == LengthUnit::Percent => TLPA::percent(l.value / 100.0),
        Dimension::Length(l) => TLPA::length(ctx.resolve_length(*l, 0.0)),
        Dimension::Calc(expr) => TLPA::calc(encode_calc_handle(arena, expr)),
    }
}

fn map_lp(dim: &Dimension, ctx: &StyleContext, arena: &mut Vec<CalcExpr>) -> TLP {
    match dim {
        Dimension::Auto => TLP::length(0.0),
        Dimension::Length(l) if l.unit == LengthUnit::Percent => TLP::percent(l.value / 100.0),
        Dimension::Length(l) => TLP::length(ctx.resolve_length(*l, 0.0)),
        Dimension::Calc(expr) => TLP::calc(encode_calc_handle(arena, expr)),
    }
}

fn map_overflow(o: Overflow) -> taffy::Overflow {
    match o {
        Overflow::Visible => taffy::Overflow::Visible,
        Overflow::Clip => taffy::Overflow::Clip,
        Overflow::Hidden => taffy::Overflow::Hidden,
        Overflow::Scroll => taffy::Overflow::Scroll,
    }
}

fn map_align_items(a: AlignItems) -> taffy::AlignItems {
    match a {
        AlignItems::Stretch => taffy::AlignItems::STRETCH,
        AlignItems::FlexStart => taffy::AlignItems::FLEX_START,
        AlignItems::FlexEnd => taffy::AlignItems::FLEX_END,
        AlignItems::Center => taffy::AlignItems::CENTER,
        AlignItems::Baseline => taffy::AlignItems::BASELINE,
    }
}

fn map_align_self(a: AlignSelf) -> Option<taffy::AlignSelf> {
    match a {
        AlignSelf::Auto => None,
        AlignSelf::Stretch => Some(taffy::AlignSelf::STRETCH),
        AlignSelf::FlexStart => Some(taffy::AlignSelf::FLEX_START),
        AlignSelf::FlexEnd => Some(taffy::AlignSelf::FLEX_END),
        AlignSelf::Center => Some(taffy::AlignSelf::CENTER),
        AlignSelf::Baseline => Some(taffy::AlignSelf::BASELINE),
    }
}

fn map_align_content(a: AlignContent) -> taffy::AlignContent {
    match a {
        AlignContent::Stretch => taffy::AlignContent::STRETCH,
        AlignContent::FlexStart => taffy::AlignContent::FLEX_START,
        AlignContent::FlexEnd => taffy::AlignContent::FLEX_END,
        AlignContent::Center => taffy::AlignContent::CENTER,
        AlignContent::SpaceBetween => taffy::AlignContent::SPACE_BETWEEN,
        AlignContent::SpaceAround => taffy::AlignContent::SPACE_AROUND,
        AlignContent::SpaceEvenly => taffy::AlignContent::SPACE_EVENLY,
    }
}

fn map_justify_content(j: JustifyContent) -> taffy::JustifyContent {
    match j {
        JustifyContent::FlexStart => taffy::JustifyContent::FLEX_START,
        JustifyContent::FlexEnd => taffy::JustifyContent::FLEX_END,
        JustifyContent::Center => taffy::JustifyContent::CENTER,
        JustifyContent::SpaceBetween => taffy::JustifyContent::SPACE_BETWEEN,
        JustifyContent::SpaceAround => taffy::JustifyContent::SPACE_AROUND,
        JustifyContent::SpaceEvenly => taffy::JustifyContent::SPACE_EVENLY,
        JustifyContent::Stretch => taffy::JustifyContent::STRETCH,
    }
}

fn map_track(track: &GridTrack, ctx: &StyleContext) -> TrackSizingFunction {
    match track {
        GridTrack::Auto => taffy::style_helpers::auto(),
        GridTrack::MinContent => taffy::style_helpers::min_content(),
        GridTrack::MaxContent => taffy::style_helpers::max_content(),
        GridTrack::Length(l) => match l.unit {
            LengthUnit::Fr => taffy::style_helpers::fr(l.value),
            LengthUnit::Percent => taffy::style_helpers::percent(l.value / 100.0),
            _ => taffy::style_helpers::length(ctx.resolve_length(*l, 0.0)),
        },
        GridTrack::MinMax(min, max) => {
            taffy::style_helpers::minmax(map_track(min, ctx).min, map_track(max, ctx).max)
        }
    }
}

fn map_placement(p: GridPlacement) -> taffy::Line<taffy::GridPlacement> {
    let start = p
        .start
        .map(taffy::style_helpers::line)
        .unwrap_or_else(taffy::style_helpers::auto);
    let end = if let Some(e) = p.end {
        taffy::style_helpers::line(e)
    } else if let Some(span) = p.span {
        taffy::style_helpers::span(span)
    } else {
        taffy::style_helpers::auto()
    };
    taffy::Line { start, end }
}
