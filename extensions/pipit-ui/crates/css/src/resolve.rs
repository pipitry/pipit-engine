//! Cascade resolution, `var(--token, fallback)` substitution, and [`StyleTrace`] generation.

use crate::{
    Declaration, PropertyId, PropertyRegistry, PropertyValue, SourceLoc, Specificity, Stylesheet,
    computed::{ComputedStyle, ComputedTransform, RuleMatchInfo, StyleContext, StyleTrace},
    properties_parse::parse_expanded_longhand_value,
    selector::{ElementView, IndexedSelector},
    trace::build_trace,
    value::{Dimension, TransformOp},
    var_expand::{VarBudget, expand_vars_computed, resolve_custom_var},
};
use std::collections::{BTreeMap, HashSet};

pub use crate::var_expand::{
    MAX_CASCADE_VAR_BYTES, MAX_CASCADE_VAR_STEPS, MAX_VAR_EXPANDED_BYTES, MAX_VAR_EXPANSION_STEPS,
    expand_vars,
};

/// Cascade and style resolver over one or more indexed [`Stylesheet`]s.
pub struct StyleResolver {
    registry: PropertyRegistry,
}

impl Default for StyleResolver {
    fn default() -> Self {
        Self {
            registry: PropertyRegistry::with_builtins(),
        }
    }
}

impl StyleResolver {
    pub fn new(registry: PropertyRegistry) -> Self {
        Self { registry }
    }

    pub fn resolve<E: ElementView>(
        &self,
        el: &E,
        sheets: &[&Stylesheet],
        inline: &[Declaration],
        parent: Option<&ComputedStyle>,
        ctx: &StyleContext,
        capture_trace: bool,
    ) -> (ComputedStyle, Option<StyleTrace>) {
        self.resolve_with_parent_trace(
            el,
            sheets,
            inline,
            parent.map(|p| (p, None)),
            ctx,
            capture_trace,
        )
    }

    pub fn resolve_with_parent_trace<E: ElementView>(
        &self,
        el: &E,
        sheets: &[&Stylesheet],
        inline: &[Declaration],
        parent: Option<(&ComputedStyle, Option<&StyleTrace>)>,
        ctx: &StyleContext,
        capture_trace: bool,
    ) -> (ComputedStyle, Option<StyleTrace>) {
        let (parent, parent_trace) = match parent {
            Some((p, t)) => (Some(p), t),
            None => (None, None),
        };
        let mut style = match parent {
            Some(p) => ComputedStyle::inherit_from(p),
            None => ComputedStyle::default(),
        };

        let mut matched: Vec<CascadeItem<'_>> = Vec::new();
        let mut candidates: Vec<IndexedSelector> = Vec::new();

        for (sheet_idx, sheet) in sheets.iter().enumerate() {
            sheet.index.candidates(el, &mut candidates);
            let mut matched_rules: Vec<(usize, Specificity)> = Vec::new();
            for cand in &candidates {
                let rule = &sheet.rules[cand.rule_index];
                let sel = &rule.selectors.0[cand.selector_index];
                if sel.matches(el) {
                    if let Some(existing) = matched_rules
                        .iter_mut()
                        .find(|(ri, _)| *ri == cand.rule_index)
                    {
                        if sel.specificity > existing.1 {
                            existing.1 = sel.specificity;
                        }
                    } else {
                        matched_rules.push((cand.rule_index, sel.specificity));
                    }
                }
            }
            for (rule_index, spec) in matched_rules {
                let rule = &sheet.rules[rule_index];
                for (decl_idx, decl) in rule.declarations.iter().enumerate() {
                    matched.push(CascadeItem {
                        important: decl.important,
                        inline: false,
                        specificity: spec,
                        sheet_order: sheet_idx as u32,
                        rule_order: rule.order,
                        decl_order: decl_idx as u32,
                        selector: &rule.selector_text,
                        decl,
                    });
                }
            }
        }

        for (decl_idx, decl) in inline.iter().enumerate() {
            matched.push(CascadeItem {
                important: decl.important,
                inline: true,
                specificity: Specificity::ZERO,
                sheet_order: u32::MAX,
                rule_order: u32::MAX,
                decl_order: decl_idx as u32,
                selector: "inline",
                decl,
            });
        }

        matched.sort_by_key(|item| {
            (
                item.important,
                item.inline,
                item.specificity,
                item.sheet_order,
                item.rule_order,
                item.decl_order,
            )
        });

        let mut trace_map: BTreeMap<String, Vec<RuleMatchInfo>> = BTreeMap::new();
        let mut var_budget = VarBudget::cascade();
        self.apply_custom_properties(
            &matched,
            &mut style,
            ctx,
            capture_trace,
            &mut trace_map,
            &mut var_budget,
        );

        // Pass 2: apply standard properties in cascade order.
        for item in &matched {
            if matches!(item.decl.property, PropertyId::Custom(_)) {
                continue;
            }
            let effective = match &item.decl.value {
                PropertyValue::VarRef(raw) => {
                    let Some(expanded) =
                        expand_vars_computed(raw, &style.custom_vars, 0, &mut var_budget)
                    else {
                        continue;
                    };
                    match parse_expanded_longhand_value(
                        &item.decl.property,
                        &expanded,
                        &item.decl.loc,
                    ) {
                        Ok(v) => v,
                        Err(_) => continue,
                    }
                }
                other => other.clone(),
            };
            apply_value(&mut style, &item.decl.property, &effective, ctx);
            if capture_trace {
                trace_map
                    .entry(item.decl.property.as_css_name().to_owned())
                    .or_default()
                    .push(RuleMatchInfo::from_loc(
                        item.selector,
                        item.specificity,
                        &item.decl.loc,
                        &item.decl.raw_value,
                        item.decl.important,
                    ));
            }
        }

        finalize_computed(&mut style, ctx);

        let trace = capture_trace.then(|| build_trace(&style, parent_trace, trace_map));
        (style, trace)
    }

    fn apply_custom_properties(
        &self,
        matched: &[CascadeItem<'_>],
        style: &mut ComputedStyle,
        ctx: &StyleContext,
        capture_trace: bool,
        trace_map: &mut BTreeMap<String, Vec<RuleMatchInfo>>,
        var_budget: &mut VarBudget,
    ) {
        let mut local_raw: BTreeMap<String, (&str, &SourceLoc)> = BTreeMap::new();
        for item in matched {
            if let PropertyId::Custom(name) = &item.decl.property {
                local_raw.insert(name.clone(), (item.decl.raw_value.as_str(), &item.decl.loc));
                if capture_trace {
                    trace_map
                        .entry(name.clone())
                        .or_default()
                        .push(RuleMatchInfo::from_loc(
                            item.selector,
                            item.specificity,
                            &item.decl.loc,
                            &item.decl.raw_value,
                            item.decl.important,
                        ));
                }
            }
        }
        if local_raw.is_empty() {
            return;
        }
        let inherited_vars = style.custom_vars.clone();
        let mut resolved_local: BTreeMap<String, Option<String>> = BTreeMap::new();
        let mut visiting: HashSet<String> = HashSet::new();
        let keys: Vec<String> = local_raw.keys().cloned().collect();
        for key in &keys {
            var_budget.run_single(|local_budget| {
                resolve_custom_var(
                    key,
                    &local_raw,
                    &inherited_vars,
                    &mut resolved_local,
                    &mut visiting,
                    0,
                    local_budget,
                );
            });
        }
        for (name, (_, loc)) in &local_raw {
            if let Some(Some(val)) = resolved_local.get(name) {
                style.custom_vars.insert(name.clone(), val.clone());
                if let Some(plugin) = self.registry.get(name)
                    && let Ok(parsed) = plugin.parse(val, loc)
                {
                    apply_value(style, &PropertyId::Custom(name.clone()), &parsed, ctx);
                }
            } else {
                style.custom_vars.remove(name);
            }
        }
    }
}

struct CascadeItem<'a> {
    important: bool,
    inline: bool,
    specificity: Specificity,
    sheet_order: u32,
    rule_order: u32,
    decl_order: u32,
    selector: &'a str,
    decl: &'a Declaration,
}

pub fn apply_value(
    style: &mut ComputedStyle,
    prop: &PropertyId,
    val: &PropertyValue,
    ctx: &StyleContext,
) {
    match (prop, val) {
        (PropertyId::Display, PropertyValue::Display(v)) => style.display = *v,
        (PropertyId::Position, PropertyValue::Position(v)) => style.position = *v,
        (PropertyId::BoxSizing, PropertyValue::BoxSizing(v)) => style.box_sizing = *v,
        (PropertyId::Top, PropertyValue::Dimension(d)) => style.top = d.clone(),
        (PropertyId::Right, PropertyValue::Dimension(d)) => style.right = d.clone(),
        (PropertyId::Bottom, PropertyValue::Dimension(d)) => style.bottom = d.clone(),
        (PropertyId::Left, PropertyValue::Dimension(d)) => style.left = d.clone(),
        (PropertyId::Width, PropertyValue::Dimension(d)) => style.width = d.clone(),
        (PropertyId::Height, PropertyValue::Dimension(d)) => style.height = d.clone(),
        (PropertyId::MinWidth, PropertyValue::Dimension(d)) => style.min_width = d.clone(),
        (PropertyId::MinHeight, PropertyValue::Dimension(d)) => style.min_height = d.clone(),
        (PropertyId::MaxWidth, PropertyValue::Dimension(d)) => style.max_width = d.clone(),
        (PropertyId::MaxHeight, PropertyValue::Dimension(d)) => style.max_height = d.clone(),
        (PropertyId::AspectRatio, PropertyValue::Number(n)) => style.aspect_ratio = Some(*n),
        (PropertyId::AspectRatio, PropertyValue::Dimension(Dimension::Auto)) => {
            style.aspect_ratio = None
        }
        (PropertyId::MarginTop, PropertyValue::Dimension(d)) => style.margin[0] = d.clone(),
        (PropertyId::MarginRight, PropertyValue::Dimension(d)) => style.margin[1] = d.clone(),
        (PropertyId::MarginBottom, PropertyValue::Dimension(d)) => style.margin[2] = d.clone(),
        (PropertyId::MarginLeft, PropertyValue::Dimension(d)) => style.margin[3] = d.clone(),
        (PropertyId::PaddingTop, PropertyValue::Dimension(d)) => style.padding[0] = d.clone(),
        (PropertyId::PaddingRight, PropertyValue::Dimension(d)) => style.padding[1] = d.clone(),
        (PropertyId::PaddingBottom, PropertyValue::Dimension(d)) => style.padding[2] = d.clone(),
        (PropertyId::PaddingLeft, PropertyValue::Dimension(d)) => style.padding[3] = d.clone(),
        (PropertyId::RowGap, PropertyValue::Dimension(d)) => style.row_gap = d.clone(),
        (PropertyId::ColumnGap, PropertyValue::Dimension(d)) => style.column_gap = d.clone(),
        (PropertyId::FlexDirection, PropertyValue::FlexDirection(v)) => style.flex_direction = *v,
        (PropertyId::FlexWrap, PropertyValue::FlexWrap(v)) => style.flex_wrap = *v,
        (PropertyId::FlexGrow, PropertyValue::Number(v)) => style.flex_grow = *v,
        (PropertyId::FlexShrink, PropertyValue::Number(v)) => style.flex_shrink = *v,
        (PropertyId::FlexBasis, PropertyValue::Dimension(d)) => style.flex_basis = d.clone(),
        (PropertyId::AlignItems, PropertyValue::AlignItems(v)) => style.align_items = *v,
        (PropertyId::AlignSelf, PropertyValue::AlignSelf(v)) => style.align_self = *v,
        (PropertyId::AlignContent, PropertyValue::AlignContent(v)) => style.align_content = *v,
        (PropertyId::JustifyContent, PropertyValue::JustifyContent(v)) => {
            style.justify_content = *v
        }
        (PropertyId::JustifyItems, PropertyValue::AlignItems(v)) => style.justify_items = *v,
        (PropertyId::JustifySelf, PropertyValue::AlignSelf(v)) => style.justify_self = *v,
        (PropertyId::GridTemplateColumns, PropertyValue::GridTracks(t)) => {
            style.grid_template_columns = t.clone()
        }
        (PropertyId::GridTemplateRows, PropertyValue::GridTracks(t)) => {
            style.grid_template_rows = t.clone()
        }
        (PropertyId::GridAutoFlow, PropertyValue::GridAutoFlow(v)) => style.grid_auto_flow = *v,
        (PropertyId::GridAutoColumns, PropertyValue::GridTracks(t)) => {
            style.grid_auto_columns = t.clone()
        }
        (PropertyId::GridAutoRows, PropertyValue::GridTracks(t)) => {
            style.grid_auto_rows = t.clone()
        }
        (PropertyId::GridColumn, PropertyValue::GridPlacement(p)) => style.grid_column = *p,
        (PropertyId::GridRow, PropertyValue::GridPlacement(p)) => style.grid_row = *p,
        (PropertyId::OverflowX, PropertyValue::Overflow(v)) => style.overflow.x = *v,
        (PropertyId::OverflowY, PropertyValue::Overflow(v)) => style.overflow.y = *v,
        (PropertyId::ZIndex, PropertyValue::Integer(z)) => style.z_index = *z,
        _ => apply_visual_value(style, prop, val, ctx),
    }
}

fn apply_visual_value(
    style: &mut ComputedStyle,
    prop: &PropertyId,
    val: &PropertyValue,
    ctx: &StyleContext,
) {
    match (prop, val) {
        (PropertyId::BackgroundColor, PropertyValue::Color(c)) => style.background_color = *c,
        (PropertyId::BackgroundImage, PropertyValue::BackgroundImage(img)) => {
            style.background_image = img.clone()
        }
        (PropertyId::BorderTopWidth, PropertyValue::Dimension(d)) => {
            style.border.top_width = ctx.resolve_dimension_px(d, 0.0).unwrap_or(0.0).max(0.0);
        }
        (PropertyId::BorderRightWidth, PropertyValue::Dimension(d)) => {
            style.border.right_width = ctx.resolve_dimension_px(d, 0.0).unwrap_or(0.0).max(0.0);
        }
        (PropertyId::BorderBottomWidth, PropertyValue::Dimension(d)) => {
            style.border.bottom_width = ctx.resolve_dimension_px(d, 0.0).unwrap_or(0.0).max(0.0);
        }
        (PropertyId::BorderLeftWidth, PropertyValue::Dimension(d)) => {
            style.border.left_width = ctx.resolve_dimension_px(d, 0.0).unwrap_or(0.0).max(0.0);
        }
        (PropertyId::BorderTopColor, PropertyValue::Color(c)) => style.border.top_color = *c,
        (PropertyId::BorderRightColor, PropertyValue::Color(c)) => style.border.right_color = *c,
        (PropertyId::BorderBottomColor, PropertyValue::Color(c)) => style.border.bottom_color = *c,
        (PropertyId::BorderLeftColor, PropertyValue::Color(c)) => style.border.left_color = *c,
        (PropertyId::BorderTopLeftRadius, PropertyValue::Dimension(d)) => {
            style.border_radius_dims[0] = d.clone();
        }
        (PropertyId::BorderTopRightRadius, PropertyValue::Dimension(d)) => {
            style.border_radius_dims[1] = d.clone();
        }
        (PropertyId::BorderBottomRightRadius, PropertyValue::Dimension(d)) => {
            style.border_radius_dims[2] = d.clone();
        }
        (PropertyId::BorderBottomLeftRadius, PropertyValue::Dimension(d)) => {
            style.border_radius_dims[3] = d.clone();
        }
        (PropertyId::OutlineWidth, PropertyValue::Dimension(d)) => {
            style.outline_width = ctx.resolve_dimension_px(d, 0.0).unwrap_or(0.0).max(0.0);
        }
        (PropertyId::OutlineColor, PropertyValue::Color(c)) => style.outline_color = *c,
        (PropertyId::OutlineOffset, PropertyValue::Dimension(d)) => {
            style.outline_offset = ctx.resolve_dimension_px(d, 0.0).unwrap_or(0.0);
        }
        (PropertyId::BoxShadow, PropertyValue::BoxShadows(list)) => {
            style.box_shadows = list
                .iter()
                .map(|s| ComputedStyle::resolve_box_shadow(s, ctx))
                .collect();
        }
        (PropertyId::Opacity, PropertyValue::Number(o)) => style.opacity = o.clamp(0.0, 1.0),
        (PropertyId::Visibility, PropertyValue::Visibility(v)) => style.visibility = *v,
        (PropertyId::Transform, PropertyValue::Transform(ops)) => style.transform_ops = ops.clone(),
        (PropertyId::TransformOrigin, PropertyValue::TransformOrigin(x, y)) => {
            style.transform_origin = [x.clone(), y.clone()];
            style.transform.origin_x = ctx.resolve_dimension_px(x, 1.0).unwrap_or(0.5);
            style.transform.origin_y = ctx.resolve_dimension_px(y, 1.0).unwrap_or(0.5);
        }
        (PropertyId::PointerEvents, PropertyValue::PointerEvents(v)) => style.pointer_events = *v,
        (PropertyId::Cursor, PropertyValue::Cursor(v)) => style.cursor = *v,
        (PropertyId::FontFamily, PropertyValue::String(s)) => style.font_family = s.clone(),
        (PropertyId::FontSize, PropertyValue::Dimension(d)) => {
            style.font_size = ctx.resolve_dimension_px(d, style.font_size).unwrap_or(16.0);
        }
        (PropertyId::FontWeight, PropertyValue::FontWeight(w)) => style.font_weight = *w,
        (PropertyId::LineHeight, PropertyValue::Number(mult)) => {
            style.line_height = Some(style.font_size * *mult);
        }
        (PropertyId::LineHeight, PropertyValue::Dimension(Dimension::Auto)) => {
            style.line_height = None
        }
        (PropertyId::LineHeight, PropertyValue::Dimension(d)) => {
            style.line_height = ctx.resolve_dimension_px(d, style.font_size);
        }
        (PropertyId::LetterSpacing, PropertyValue::Dimension(d)) => {
            style.letter_spacing = ctx.resolve_dimension_px(d, style.font_size).unwrap_or(0.0);
        }
        (PropertyId::Color, PropertyValue::Color(c)) => {
            style.color = *c;
            style.inherits_color = false;
        }
        (PropertyId::TextAlign, PropertyValue::TextAlign(v)) => style.text_align = *v,
        (PropertyId::WhiteSpace, PropertyValue::WhiteSpace(v)) => style.white_space = *v,
        (PropertyId::WordBreak, PropertyValue::WordBreak(v)) => style.word_break = *v,
        (PropertyId::TextOverflow, PropertyValue::TextOverflow(v)) => style.text_overflow = *v,
        (PropertyId::TextShadow, PropertyValue::TextShadow(s)) => {
            style.text_shadow = s
                .as_ref()
                .map(|spec| ComputedStyle::resolve_text_shadow(spec, ctx));
        }
        (PropertyId::Transition, PropertyValue::Transitions(list)) => {
            style.transitions = list.clone();
        }
        (PropertyId::Animation, PropertyValue::Animations(list)) => {
            style.animations = list.clone();
        }
        (PropertyId::BorderImageSource, PropertyValue::BorderImageSource(src)) => {
            style.border_image_source = src.clone();
        }
        (PropertyId::BorderImageSlice, PropertyValue::NineSlice(ns)) => {
            style.nine_slice = Some(*ns)
        }
        (_, PropertyValue::DesignCanvas(dc)) => style.design_canvas = Some(*dc),
        (_, PropertyValue::ImageRect(ir)) => style.image_rect = Some(*ir),
        (_, PropertyValue::ImageTint(c)) => style.image_tint = *c,
        _ => {}
    }
}

fn finalize_computed(style: &mut ComputedStyle, ctx: &StyleContext) {
    for i in 0..4 {
        style.border.radius[i] = ctx
            .resolve_dimension_px(&style.border_radius_dims[i], 0.0)
            .unwrap_or(0.0)
            .max(0.0);
    }
    let mut tf = ComputedTransform {
        origin_x: style.transform.origin_x,
        origin_y: style.transform.origin_y,
        ..ComputedTransform::default()
    };
    for op in &style.transform_ops {
        match op {
            TransformOp::Translate(x, y) => {
                tf.translate_x += ctx.resolve_dimension_px(x, 0.0).unwrap_or(0.0);
                tf.translate_y += ctx.resolve_dimension_px(y, 0.0).unwrap_or(0.0);
            }
            TransformOp::TranslateX(x) => {
                tf.translate_x += ctx.resolve_dimension_px(x, 0.0).unwrap_or(0.0);
            }
            TransformOp::TranslateY(y) => {
                tf.translate_y += ctx.resolve_dimension_px(y, 0.0).unwrap_or(0.0);
            }
            TransformOp::Scale(sx, sy) => {
                tf.scale_x *= *sx;
                tf.scale_y *= *sy;
            }
            TransformOp::ScaleX(sx) => tf.scale_x *= *sx,
            TransformOp::ScaleY(sy) => tf.scale_y *= *sy,
            TransformOp::RotateDeg(deg) => tf.rotate_deg += *deg,
        }
    }
    style.transform = tf;
}

/// Evaluate a single keyframe declaration value into a [`PropertyValue`] with `var()` expanded.
pub fn resolve_keyframe_decl(
    decl: &Declaration,
    vars: &BTreeMap<String, String>,
) -> Option<PropertyValue> {
    match &decl.value {
        PropertyValue::VarRef(raw) => {
            let mut budget = VarBudget::single();
            let expanded = expand_vars_computed(raw, vars, 0, &mut budget)?;
            parse_expanded_longhand_value(&decl.property, &expanded, &decl.loc).ok()
        }
        other => Some(other.clone()),
    }
}

pub fn make_inline_loc(file: &str) -> SourceLoc {
    SourceLoc::new(file, 1, 1)
}
