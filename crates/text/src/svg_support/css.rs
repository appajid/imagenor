//! Bounded CSS cascade used only for SVG reference-depth admission.
//! Adapted from craft-libs SVG paths helpers (MIT/Apache-2.0); renderer styling remains usvg’s.
pub type StyleMap = std::collections::HashMap<String, String>;
pub(super) const MAX_CSS_SELECTOR_CHECKS: usize = 5_000_000;
#[derive(Debug)]
pub struct Error(pub String);
fn svg_error(path: &str, msg: &str) -> Error {
    Error(format!("{path}: {msg}"))
}
fn push_warning(warnings: &mut Vec<String>, dropped: &mut usize, message: String) {
    if warnings.len() < 64 {
        warnings.push(message)
    } else {
        *dropped = dropped.saturating_add(1);
    }
}
pub const MAX_CSS_BYTES: usize = 1024 * 1024;
const MAX_CSS_RULES: usize = 10_000;
const MAX_CSS_PROPERTIES: usize = 32;
const SUPPORTED_STYLE_PROPERTIES: &[&str] = &["display", "visibility", "fill", "fill-rule", "stroke", "stroke-width", "color", "clip-path", "mask", "filter"];

/// Whether the cascade tracks `property`: the properties above and the caller’s extra properties.
fn supported(extra: &[&str], property: &str) -> bool {
    SUPPORTED_STYLE_PROPERTIES.contains(&property) || extra.contains(&property)
}

type CssPriority = (bool, u32, u32, u32, usize);
type CascadeWinners = std::collections::HashMap<String, (CssPriority, String)>;

#[derive(Clone)]
pub(crate) struct CssRule {
    selectors: Vec<SimpleSelector>,
    declarations: StyleMap,
    important: std::collections::HashSet<String>,
    order: usize,
}

#[derive(Clone)]
struct SimpleSelector {
    compounds: Vec<CompoundSelector>,
    /// Between consecutive compounds: ' ' descendant, '>' child, '+' next sibling,
    /// '~' later sibling (Selectors Level 3 §8).
    combinators: Vec<char>,
    specificity: (u32, u32, u32),
}

/// `[name]` or `[name op value]`, op one of `=`, `~`, `^`, `$`, `*`, `|`.
type AttributeSelector = (String, Option<(char, String)>);

#[derive(Clone, Default)]
struct CompoundSelector {
    tag: Option<String>,
    id: Option<String>,
    classes: Vec<String>,
    attributes: Vec<AttributeSelector>,
    first_child: bool,
    last_child: bool,
    root: bool,
    /// `:not(…)` arguments; each is a compound without its own `:not`.
    nots: Vec<CompoundSelector>,
}

impl CompoundSelector {
    fn matches(&self, node: super::usvg::roxmltree::Node<'_, '_>) -> bool {
        if self.tag.as_deref().is_some_and(|tag| tag != "*" && tag != node.tag_name().name()) {
            return false;
        }
        if self.id.as_deref().is_some_and(|id| node.attribute("id") != Some(id)) {
            return false;
        }
        let class_attribute = node.attribute("class").unwrap_or("");
        if self.classes.iter().any(|class| !class_attribute.split_ascii_whitespace().any(|word| word == class)) {
            return false;
        }
        if (self.first_child && node.prev_sibling_element().is_some())
            || (self.last_child && node.next_sibling_element().is_some())
            || (self.root && node.parent_element().is_some())
            || self.nots.iter().any(|not| not.matches(node))
        {
            return false;
        }
        self.attributes.iter().all(|(name, test)| {
            let Some(actual) = node.attribute(name.as_str()) else {
                return false;
            };
            let Some((op, value)) = test else {
                return true;
            };
            let value = value.as_str();
            match op {
                '=' => actual == value,
                '~' => actual.split_ascii_whitespace().any(|word| word == value),
                '^' => !value.is_empty() && actual.starts_with(value),
                '$' => !value.is_empty() && actual.ends_with(value),
                '*' => !value.is_empty() && actual.contains(value),
                '|' => actual == value || actual.strip_prefix(value).is_some_and(|rest| rest.starts_with('-')),
                _ => false,
            }
        })
    }

    fn specificity(&self) -> (u32, u32, u32) {
        let mut total = (
            u32::from(self.id.is_some()),
            (self.classes.len() + self.attributes.len()) as u32 + u32::from(self.first_child) + u32::from(self.last_child) + u32::from(self.root),
            u32::from(self.tag.as_deref().is_some_and(|tag| tag != "*")),
        );
        // `:not()` counts as its argument (Selectors Level 3 §16).
        for not in &self.nots {
            let (a, b, c) = not.specificity();
            total = (total.0 + a, total.1 + b, total.2 + c);
        }
        total
    }
}

impl SimpleSelector {
    /// Whether `node` matches. Each compound tested on a parent, ancestor or sibling during the walk
    /// adds one to `checks`; past `MAX_CSS_SELECTOR_CHECKS` the walk stops (the caller then refuses the
    /// document), so a flat run of siblings under `a ~ b` cannot cost one walk per element unbounded.
    fn matches(&self, node: super::usvg::roxmltree::Node<'_, '_>, checks: &mut usize) -> bool {
        let Some(last) = self.compounds.last() else {
            return false;
        };
        if !last.matches(node) {
            return false;
        }
        let mut current = node;
        for index in (0..self.combinators.len()).rev() {
            let (Some(previous), Some(combinator)) = (self.compounds.get(index), self.combinators.get(index)) else {
                return false;
            };
            // shortcut: descendant and later-sibling steps take the nearest match without
            // backtracking, which misses a few long selector chains; fine for SVG styling.
            let mut step = |n: &super::usvg::roxmltree::Node<'_, '_>| {
                *checks = checks.saturating_add(1);
                *checks <= MAX_CSS_SELECTOR_CHECKS && previous.matches(*n)
            };
            let found = match combinator {
                '>' => current.parent_element().filter(&mut step),
                '+' => current.prev_sibling_element().filter(&mut step),
                ' ' => current.ancestors().skip(1).find(|n| n.is_element() && step(n)),
                '~' => {
                    let mut sibling = current.prev_sibling_element();
                    while let Some(candidate) = sibling {
                        if step(&candidate) {
                            break;
                        }
                        sibling = candidate.prev_sibling_element();
                    }
                    sibling
                }
                _ => None,
            };
            let Some(next) = found else {
                return false;
            };
            current = next;
        }
        true
    }
}

/// CSS block at-rules whose content never styles geometry; skipped without a warning.
const QUIET_AT_RULES: &[&str] = &["font-face", "keyframes", "-webkit-keyframes", "page", "counter-style", "charset", "namespace"];

pub(crate) fn parse_stylesheets(
    root: super::usvg::roxmltree::Node<'_, '_>,
    extra: &[&str],
    path_name: &str,
    warnings: &mut Vec<String>,
) -> Result<Vec<CssRule>, Error> {
    let mut rules = Vec::new();
    let mut dropped = 0usize;
    let mut warn = |message: String| push_warning(warnings, &mut dropped, message);
    for node in root.descendants().filter(|node| node.is_element() && node.tag_name().name() == "style") {
        if let Some(media) = node.attribute("media")
            && !matches!(media.trim(), "" | "all" | "screen")
        {
            continue;
        }
        let stylesheet = node.text().unwrap_or("");
        if stylesheet.len() > MAX_CSS_BYTES {
            return Err(svg_error(path_name, "CSS stylesheet exceeds the 1 MiB limit"));
        }
        let stylesheet = strip_css_comments(stylesheet);
        let mut rest = stylesheet.as_str();
        loop {
            rest = rest.trim_start();
            if rest.is_empty() {
                break;
            }
            if let Some(at_rule) = rest.strip_prefix('@') {
                let name: String = at_rule.chars().take_while(|ch| ch.is_ascii_alphanumeric() || *ch == '-').take(64).collect::<String>().to_ascii_lowercase();
                let quiet = QUIET_AT_RULES.contains(&name.as_str());
                match (rest.find('{'), rest.find(';')) {
                    (Some(open), semi) if semi.is_none_or(|semi| open < semi) => {
                        let close = matching_brace(rest, open).ok_or_else(|| svg_error(path_name, "malformed CSS at-rule"))?;
                        if !quiet {
                            warn(format!("CSS @{name} block ignored; its rules are not applied"));
                        }
                        rest = rest.get(close + 1..).unwrap_or("");
                    }
                    (_, Some(semi)) => {
                        if !quiet {
                            warn(format!("CSS @{name} ignored (external stylesheets are not loaded)"));
                        }
                        rest = rest.get(semi + 1..).unwrap_or("");
                    }
                    _ => return Err(svg_error(path_name, "malformed CSS at-rule")),
                }
                continue;
            }
            let (Some(open), Some(close)) = (rest.find('{'), rest.find('}')) else {
                return Err(svg_error(path_name, "malformed CSS rule"));
            };
            if close < open {
                return Err(svg_error(path_name, "malformed CSS rule"));
            }
            let selector_text = rest.get(..open).unwrap_or("").trim();
            let raw_declarations = rest.get(open + 1..close).unwrap_or("");
            rest = rest.get(close + 1..).unwrap_or("");
            if selector_text.is_empty() {
                continue;
            }
            let (declarations, important) = parse_declarations(raw_declarations, extra, path_name)?;
            for selector in split_selector_list(selector_text) {
                let Some(parsed) = parse_selector(selector.trim()) else {
                    warn(format!("unsupported CSS selector {:?}; its rule is not applied", selector.chars().take(64).collect::<String>()));
                    continue;
                };
                rules.push(CssRule { selectors: vec![parsed], declarations: declarations.clone(), important: important.clone(), order: rules.len() });
                if rules.len() > MAX_CSS_RULES {
                    return Err(svg_error(path_name, "CSS exceeds the 10,000-rule limit"));
                }
            }
        }
    }
    if dropped > 0 {
        warnings.push(format!("…and {dropped} more CSS warnings"));
    }
    Ok(rules)
}

/// Byte index of the `}` closing the `{` at `open`, counting nested blocks.
fn matching_brace(text: &str, open: usize) -> Option<usize> {
    let mut depth = 0usize;
    for (index, byte) in text.bytes().enumerate().skip(open) {
        match byte {
            b'{' => depth += 1,
            b'}' => {
                depth = depth.checked_sub(1)?;
                if depth == 0 {
                    return Some(index);
                }
            }
            _ => {}
        }
    }
    None
}

fn strip_css_comments(raw: &str) -> String {
    let mut output = String::with_capacity(raw.len());
    let mut rest = raw;
    while let Some(start) = rest.find("/*") {
        output.push_str(&rest[..start]);
        let Some(end) = rest[start + 2..].find("*/") else {
            return output;
        };
        rest = &rest[start + end + 4..];
    }
    output.push_str(rest);
    output
}

fn split_selector_list(raw: &str) -> Vec<&str> {
    let mut selectors = Vec::new();
    let mut depth = 0usize;
    let mut start = 0usize;
    for (index, ch) in raw.char_indices() {
        match ch {
            '[' | '(' => depth += 1,
            ']' | ')' => depth = depth.saturating_sub(1),
            ',' if depth == 0 => {
                selectors.push(raw[start..index].trim());
                start = index + 1;
            }
            _ => {}
        }
    }
    selectors.push(raw[start..].trim());
    selectors
}

fn parse_selector(raw: &str) -> Option<SimpleSelector> {
    let mut compounds = Vec::new();
    let mut combinators = Vec::new();
    let mut compound = String::new();
    let mut depth = 0usize;
    let mut pending_space = false;
    for ch in raw.chars() {
        if matches!(ch, '[' | '(') {
            depth += 1;
            compound.push(ch);
        } else if matches!(ch, ']' | ')') {
            depth = depth.saturating_sub(1);
            compound.push(ch);
        } else if depth == 0 && ch.is_ascii_whitespace() {
            if !compound.is_empty() {
                compounds.push(parse_compound(&compound)?);
                compound.clear();
                pending_space = true;
            }
        } else if depth == 0 && matches!(ch, '>' | '+' | '~') {
            if !compound.is_empty() {
                compounds.push(parse_compound(&compound)?);
                compound.clear();
            } else if compounds.is_empty() || combinators.len() == compounds.len() {
                return None;
            }
            pending_space = false;
            combinators.push(ch);
        } else {
            if pending_space {
                combinators.push(' ');
                pending_space = false;
            }
            compound.push(ch);
        }
    }
    if !compound.is_empty() {
        compounds.push(parse_compound(&compound)?);
    }
    if compounds.is_empty() || combinators.len() + 1 != compounds.len() {
        return None;
    }
    let specificity = compounds.iter().fold((0, 0, 0), |total, part| {
        let (a, b, c) = part.specificity();
        (total.0 + a, total.1 + b, total.2 + c)
    });
    Some(SimpleSelector { compounds, combinators, specificity })
}

fn parse_compound(raw: &str) -> Option<CompoundSelector> {
    let mut selector = CompoundSelector::default();
    let chars: Vec<char> = raw.chars().collect();
    let mut index = 0usize;
    let name_char = |ch: &char| ch.is_ascii_alphanumeric() || matches!(ch, '-' | '_');
    if chars.first().is_some_and(|ch| *ch == '*' || ch.is_ascii_alphabetic() || *ch == '_') {
        let start = index;
        index += 1;
        while chars.get(index).is_some_and(|ch| name_char(ch) || *ch == '*') {
            index += 1;
        }
        selector.tag = Some(chars[start..index].iter().collect());
    }
    while let Some(&marker) = chars.get(index) {
        match marker {
            '#' | '.' => {
                index += 1;
                let start = index;
                while chars.get(index).is_some_and(name_char) {
                    index += 1;
                }
                if start == index {
                    return None;
                }
                let value: String = chars[start..index].iter().collect();
                if marker == '#' {
                    if selector.id.replace(value).is_some() {
                        return None;
                    }
                } else {
                    selector.classes.push(value);
                }
            }
            '[' => {
                index += 1;
                let start = index;
                while chars.get(index).is_some_and(|ch| *ch != ']') {
                    index += 1;
                }
                if index == chars.len() {
                    return None;
                }
                let content: String = chars[start..index].iter().collect();
                index += 1;
                selector.attributes.push(parse_attribute_selector(&content)?);
            }
            ':' => {
                index += 1;
                let start = index;
                while chars.get(index).is_some_and(name_char) {
                    index += 1;
                }
                let name: String = chars[start..index].iter().collect::<String>().to_ascii_lowercase();
                match name.as_str() {
                    "first-child" => selector.first_child = true,
                    "last-child" => selector.last_child = true,
                    "root" => selector.root = true,
                    "not" => {
                        if chars.get(index) != Some(&'(') {
                            return None;
                        }
                        let start = index + 1;
                        let end = start + chars.get(start..)?.iter().position(|ch| *ch == ')')?;
                        let inner: String = chars.get(start..end)?.iter().collect();
                        // One level only (Selectors Level 3): no recursion on hostile input.
                        if inner.contains(':') && inner.to_ascii_lowercase().contains(":not") {
                            return None;
                        }
                        selector.nots.push(parse_compound(inner.trim())?);
                        index = end + 1;
                    }
                    _ => return None,
                }
            }
            _ => return None,
        }
    }
    let empty = selector.tag.is_none()
        && selector.id.is_none()
        && selector.classes.is_empty()
        && selector.attributes.is_empty()
        && !selector.first_child
        && !selector.last_child
        && !selector.root
        && selector.nots.is_empty();
    (!empty).then_some(selector)
}

/// The inside of `[…]`: `name`, or `name` `op=` `value` with optional quotes.
fn parse_attribute_selector(content: &str) -> Option<AttributeSelector> {
    let Some((left, value)) = content.split_once('=') else {
        let name = content.trim();
        return (!name.is_empty()).then(|| (name.to_string(), None));
    };
    let left = left.trim_end();
    let (name, op) = match left.chars().last() {
        Some(op @ ('~' | '^' | '$' | '*' | '|')) => (&left[..left.len() - 1], op),
        _ => (left, '='),
    };
    let name = name.trim();
    if name.is_empty() {
        return None;
    }
    let value = value.trim().trim_matches(['"', '\'']);
    Some((name.to_string(), Some((op, value.to_string()))))
}

fn parse_declarations(raw: &str, extra: &[&str], path_name: &str) -> Result<(StyleMap, std::collections::HashSet<String>), Error> {
    let mut declarations = StyleMap::new();
    let mut important = std::collections::HashSet::new();
    for declaration in strip_css_comments(raw).split(';') {
        let Some((property, value)) = declaration.split_once(':') else {
            if !declaration.trim().is_empty() {
                return Err(svg_error(path_name, "malformed CSS declaration"));
            }
            continue;
        };
        let property = property.trim().to_ascii_lowercase();
        if !supported(extra, property.as_str()) {
            continue;
        }
        if declarations.len() >= MAX_CSS_PROPERTIES {
            return Err(svg_error(path_name, "CSS rule has too many declarations"));
        }
        let (value, is_important) = strip_important(value.trim());
        if is_important {
            important.insert(property.clone());
        }
        declarations.insert(property, value.trim().to_string());
    }
    Ok((declarations, important))
}

pub(crate) fn computed_style(
    node: super::usvg::roxmltree::Node<'_, '_>,
    inherited: &StyleMap,
    rules: &[CssRule],
    extra: &[&str],
    checks: &mut usize,
) -> StyleMap {
    let mut result = inherited.clone();
    result.remove("display");
    let mut winners = CascadeWinners::new();
    // SVG presentation attributes participate below every author stylesheet rule.
    for (property, value) in style_properties(node, extra) {
        result.insert(property, value);
    }
    for rule in rules {
        for selector in &rule.selectors {
            if selector.matches(node, checks) {
                let (ids, classes, tags) = selector.specificity;
                for (property, value) in &rule.declarations {
                    let priority = (rule.important.contains(property), ids, classes, tags, rule.order);
                    if winners.get(property).is_none_or(|(old_priority, _)| priority >= *old_priority) {
                        winners.insert(property.clone(), (priority, value.clone()));
                    }
                }
            }
        }
    }
    let mut important_winners = std::collections::HashSet::new();
    for (property, (priority, value)) in &winners {
        result.insert(property.clone(), value.clone());
        if priority.0 {
            important_winners.insert(property.clone());
        }
    }
    let mut inline_winners = std::collections::HashMap::<String, (bool, String)>::new();
    if let Some(inline) = node.attribute("style") {
        for declaration in inline.split(';') {
            let Some((property, value)) = declaration.split_once(':') else {
                continue;
            };
            let property = property.trim().to_ascii_lowercase();
            if !supported(extra, property.as_str()) {
                continue;
            }
            let (value, important) = strip_important(value.trim());
            if inline_winners.get(&property).is_none_or(|(old_important, _)| important || !old_important) {
                inline_winners.insert(property, (important, value.to_string()));
            }
        }
    }
    for (property, (important, value)) in inline_winners {
        if important || !important_winners.contains(&property) {
            result.insert(property, value);
        }
    }
    result
}

fn strip_important(value: &str) -> (&str, bool) {
    let trimmed = value.trim();
    let lower = trimmed.to_ascii_lowercase();
    if lower.ends_with("!important") { (&trimmed[..trimmed.len() - "!important".len()], true) } else { (trimmed, false) }
}

fn style_properties(node: super::usvg::roxmltree::Node<'_, '_>, extra: &[&str]) -> StyleMap {
    let mut properties = StyleMap::new();
    for key in SUPPORTED_STYLE_PROPERTIES.iter().chain(extra) {
        if let Some(value) = node.attribute(*key) {
            properties.insert((*key).to_string(), value.trim().to_string());
        }
    }
    if let Some(inline) = node.attribute("style") {
        for declaration in inline.split(';') {
            if let Some((property, value)) = declaration.split_once(':') {
                let property = property.trim().to_ascii_lowercase();
                if supported(extra, property.as_str()) {
                    let (value, _) = strip_important(value.trim());
                    properties.insert(property, value.trim().to_string());
                }
            }
        }
    }
    properties
}
