//! What a new bot looks like when nobody chose: one line in its own colour, kept as `b1-<shape>-<rrggbb>`.
//! The console draws it (`web/src/logo/botLook.ts`, whose lists are the same).
use crate::data::records::crew::Crew;

const SHAPES: [&str; 6] = ["bear", "plain", "cat", "sprout", "curl", "bunny"];
const COLORS: [&str; 6] = ["c97a12", "2f6fd6", "d64f79", "16825c", "6f4fd0", "0f7f94"];

/// The shape and the colour the others have least, and not both as one of them.
fn fresh<'a>(others: impl Iterator<Item = &'a str>) -> String {
    let others: Vec<(&str, &str)> = others.filter_map(|look| look.strip_prefix("b1-")?.split_once('-')).collect();
    let shape = SHAPES.into_iter().min_by_key(|s| others.iter().filter(|o| o.0 == *s).count()).unwrap_or_default();
    let color = COLORS.into_iter().min_by_key(|c| (others.contains(&(shape, c)), others.iter().filter(|o| o.1 == *c).count())).unwrap_or_default();
    format!("b1-{shape}-{color}")
}

/// Gives the lead and every member without a look one: the lead unlike the other leads, a member unlike its crew.
pub(super) fn fill(crew: &mut Crew, crews: &[Crew]) {
    if crew.logo.is_empty() { crew.logo = fresh(crews.iter().filter(|c| c.id != crew.id).map(|c| c.logo.as_str())); }
    for at in 0..crew.members.len() {
        if !crew.members[at].logo.is_empty() { continue; }
        crew.members[at].logo = fresh(std::iter::once(&crew.logo).chain(crew.members.iter().map(|m| &m.logo)).map(String::as_str));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::data::records::crew::Member;
    use std::collections::HashSet;

    #[test]
    fn bots_without_a_look_get_one_nobody_else_has() {
        let member = |id: usize| Member { id: format!("m{id}"), ..Default::default() };
        let other = Crew { id: "other".into(), logo: "b1-bear-c97a12".into(), ..Default::default() };
        let mut crew = Crew { id: "notes".into(), members: (0..8).map(member).collect(), ..Default::default() };
        crew.members[2].logo = "b1-cat-123456".into();
        fill(&mut crew, &[other]);
        assert_eq!((crew.logo.as_str(), crew.members[2].logo.as_str()), ("b1-plain-2f6fd6", "b1-cat-123456"));
        let all: HashSet<&str> = crew.members.iter().map(|m| m.logo.as_str()).chain([crew.logo.as_str()]).collect();
        assert_eq!(all.len(), 9);
        // What they have stays.
        let before = crew.clone();
        fill(&mut crew, &[]);
        assert_eq!(serde_json::to_value(&crew).unwrap(), serde_json::to_value(&before).unwrap());
    }

    #[test]
    fn the_console_knows_every_shape_and_colour() {
        let web = include_str!("../../../../web/src/logo/botLook.ts");
        for shape in SHAPES { assert!(web.contains(&format!("\"{shape}\"")), "{shape}"); }
        for color in COLORS { assert!(web.contains(&format!("\"#{color}\"")), "{color}"); }
    }
}
