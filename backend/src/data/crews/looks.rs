//! What a new bot looks like when nobody chose: a shape in a colour, kept as `b1-<shape>-<rrggbb>`. What else the owner
//! chose is behind that: the material, and for a lead the colours of line and body and a line of its own.
//! The console draws it (`web/src/logo/botLook.ts`, whose lists are the same).
use crate::data::records::crew::Crew;

const SHAPES: [&str; 7] = ["bear", "plain", "cat", "sprout", "curl", "bunny", "drop"];
const COLORS: [&str; 6] = ["f29a0c", "2f74f5", "ee5488", "0fa371", "7c5cf0", "0aa2b8"];

/// The shape and the colour the others have least, and not both as one of them.
fn fresh<'a>(others: impl Iterator<Item = &'a str>) -> String {
    let others: Vec<(&str, &str)> = others
        .filter_map(|look| {
            let mut parts = look.strip_prefix("b1-")?.split('-');
            Some((parts.next()?, parts.next()?))
        })
        .collect();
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
        let other = Crew { id: "other".into(), logo: "b1-bear-f29a0c-fur".into(), ..Default::default() };
        let mut crew = Crew { id: "notes".into(), members: (0..8).map(member).collect(), ..Default::default() };
        crew.members[2].logo = "b1-cat-123456".into();
        fill(&mut crew, &[other]);
        assert_eq!((crew.logo.as_str(), crew.members[2].logo.as_str()), ("b1-plain-2f74f5", "b1-cat-123456"));
        let all: HashSet<&str> = crew.members.iter().map(|m| m.logo.as_str()).chain([crew.logo.as_str()]).collect();
        assert_eq!(all.len(), 9);
        // What they have stays.
        let before = crew.clone();
        fill(&mut crew, &[]);
        assert_eq!(serde_json::to_value(&crew).unwrap(), serde_json::to_value(&before).unwrap());
    }

    /// A line of its own is a long run of letters and digits, and must not be taken for a secret.
    #[test]
    fn a_look_with_everything_chosen_is_kept_as_it_is() {
        let look = "b1-cat-7c5cf0-fur-1b1c21f4ca6c-i0i090-evc4g9bfhpasj5a7km9om498nn8wp78nqr8jsb8mtu8xv79pw4axw9chvvdzv5fdu9gnt9hu\
            s5iyqyjzpqkyoglun5mplsnhkfo8j0owhkpig4q2emqjd3qxbkr8a0rf8grg6wr95gqq49pq3qoa3vmr4glb59jy68iq7ahl8fgj9mfjawelc6\
            dpdicwevc4-181a1f1m1v23292d2d29231v1m1f1a18";
        assert_eq!(super::super::short(&serde_json::json!(look), super::super::LOGO_MAX_CHARS).as_deref(), Some(look));
    }

    #[test]
    fn the_console_knows_every_shape_and_colour() {
        let web = include_str!("../../../../web/src/logo/botLook.ts");
        for shape in SHAPES { assert!(web.contains(&format!("\"{shape}\"")), "{shape}"); }
        for color in COLORS { assert!(web.contains(&format!("\"#{color}\"")), "{color}"); }
    }
}
