//! The structures of certificates and revocation lists that decide who is trusted, read as
//! OpenSSL's templates do: a field that is unknown, out of order or malformed spoils the whole.
use super::certificate::has_texts;
use x509_parser::prelude::{FromDer, GeneralName, X509Name};

#[derive(Clone, Copy)]
struct Element<'a> {
    tag: u8,
    body: &'a [u8],
    raw: &'a [u8],
}
const SEQUENCE: u8 = 0x30;

/// The length and the number of bytes it takes. OpenSSL's other form, up to an end marker, is
/// refused.
fn length(bytes: &[u8]) -> Option<(usize, usize)> {
    let first = usize::from(*bytes.first()?);
    if first < 0x80 {
        return Some((first, 1));
    }
    let digits = bytes.get(1..=first - 0x80)?;
    let fits = (1..=4).contains(&digits.len());
    let length = digits
        .iter()
        .fold(0, |sum, one| sum << 8 | usize::from(*one));
    fits.then_some((length, digits.len() + 1))
}
fn split(bytes: &[u8]) -> Option<(Element<'_>, &[u8])> {
    let tag = *bytes.first()?;
    let (length, size) = length(&bytes[1..])?;
    let end = length.checked_add(size + 1)?;
    let raw = bytes.get(..end)?;
    let body = &raw[size + 1..];
    (tag & 0x1f != 0x1f).then_some((Element { tag, body, raw }, &bytes[end..]))
}
fn all(mut bytes: &[u8]) -> Option<Vec<Element<'_>>> {
    let mut found = Vec::new();
    while !bytes.is_empty() {
        let (element, rest) = split(bytes)?;
        found.push(element);
        bytes = rest;
    }
    Some(found)
}
impl<'a> Element<'a> {
    fn parts(self, tag: u8) -> Option<Vec<Element<'a>>> {
        if self.tag != tag {
            return None;
        }
        all(self.body)
    }
    fn only(self, tag: u8) -> Option<Element<'a>> {
        match self.parts(tag)?[..] {
            [one] => Some(one),
            _ => None,
        }
    }
}
/// The parts of the sequence that an extension holds; OpenSSL overlooks what comes after it.
fn sequence(value: &[u8]) -> Option<Vec<Element<'_>>> {
    split(value)?.0.parts(SEQUENCE)
}
/// The optional fields with these tags, in this order; None when another one is there.
fn fields<'a, const N: usize>(
    parts: &[Element<'a>],
    tags: [u8; N],
) -> Option<[Option<Element<'a>>; N]> {
    let mut rest = parts.iter().copied().peekable();
    let found = tags.map(|tag| rest.next_if(|one| one.tag == tag));
    rest.next().is_none().then_some(found)
}
/// An integer in its shortest form, the only one there is.
pub(super) fn is_integer(body: &[u8]) -> bool {
    match body {
        [] => false,
        [0, next, ..] => *next >= 0x80,
        [0xff, next, ..] => *next < 0x80,
        _ => true,
    }
}
fn flag(field: Option<Element<'_>>) -> Option<bool> {
    match field.map(|one| one.body) {
        None => Some(false),
        Some([value]) => Some(*value != 0),
        Some(_) => None,
    }
}
fn is_identifier(body: &[u8]) -> bool {
    let starts = std::iter::once(&0).chain(body).zip(body);
    // no number has a digit of zero in front
    let padded = starts
        .into_iter()
        .any(|(last, one)| *last < 0x80 && *one == 0x80);
    body.last().is_some_and(|last| *last < 0x80) && !padded
}

/// The algorithm of `der`, a signed document, which must name the same one inside and outside of
/// what is signed.
pub(super) fn algorithm(der: &[u8]) -> Option<&[u8]> {
    let [signed, outer, _] = sequence(der)?[..] else {
        return None;
    };
    let parts = signed.parts(SEQUENCE)?;
    let inner = parts.iter().find(|one| one.tag == SEQUENCE)?;
    (inner.raw == outer.raw).then_some(outer.body)
}

/// Seconds and `Z`, and nothing else: the one form that dates of certificates have.
fn is_plain_date(one: &Element<'_>) -> bool {
    let digits = match one.tag {
        0x17 => 12,
        0x18 => 14,
        _ => return false,
    };
    let Some((b'Z', date)) = one.body.split_last() else {
        return false;
    };
    date.len() == digits && date.iter().all(u8::is_ascii_digit)
}
/// Whether the first and the last date of a certificate have that form.
pub(super) fn plain_dates(der: &[u8]) -> Option<[bool; 2]> {
    let signed = *sequence(der)?.first()?;
    let parts = signed.parts(SEQUENCE)?;
    // after the algorithm and the issuer
    let dates = parts.iter().filter(|one| one.tag == SEQUENCE).nth(2)?;
    match dates.parts(SEQUENCE)?[..] {
        [from, to] => Some([is_plain_date(&from), is_plain_date(&to)]),
        _ => None,
    }
}

fn other_name(one: Element<'_>) -> bool {
    let parts = one.parts(0xa0);
    let Some([kind, value]) = parts.as_deref() else {
        return false;
    };
    kind.tag == 6 && is_identifier(kind.body) && value.only(0xa0).is_some()
}
fn directory_name(one: Element<'_>) -> bool {
    X509Name::from_der(one.body).is_ok_and(|(rest, name)| rest.is_empty() && has_texts(&name))
}
fn name(one: Element<'_>) -> Option<GeneralName<'_>> {
    let good = match one.tag {
        0x81 | 0x82 | 0x86 | 0x87 => true,
        0xa0 => other_name(one),
        0xa3 | 0xa5 => all(one.body).is_some(),
        0xa4 => directory_name(one),
        0x88 => is_identifier(one.body),
        _ => false,
    };
    let read = || GeneralName::from_der(one.raw).ok().map(|(_, name)| name);
    good.then(read).flatten()
}
fn every_name(parts: Vec<Element<'_>>) -> Option<Vec<GeneralName<'_>>> {
    parts.into_iter().map(name).collect()
}
pub(super) fn names(value: &[u8]) -> Option<Vec<GeneralName<'_>>> {
    every_name(sequence(value)?)
}

/// One tree of names of a constraint. `whole`: without a minimum or a maximum depth, which
/// OpenSSL does not support.
pub(super) struct Tree<'a> {
    pub base: GeneralName<'a>,
    pub whole: bool,
}
#[derive(Default)]
pub(super) struct NameLimits<'a> {
    pub permitted: Vec<Tree<'a>>,
    pub excluded: Vec<Tree<'a>>,
}
fn tree(one: Element<'_>) -> Option<Tree<'_>> {
    let parts = one.parts(SEQUENCE)?;
    let (base, range) = parts.split_first()?;
    let [least, most] = fields(range, [0x80, 0x81])?;
    let good = [least, most]
        .iter()
        .flatten()
        .all(|one| is_integer(one.body));
    good.then_some(Tree {
        base: name(*base)?,
        whole: most.is_none() && least.is_none_or(|least| least.body == [0]),
    })
}
fn trees(field: Option<Element<'_>>) -> Option<Vec<Tree<'_>>> {
    match field {
        Some(field) => all(field.body)?.into_iter().map(tree).collect(),
        None => Some(Vec::new()),
    }
}
pub(super) fn name_limits(value: &[u8]) -> Option<NameLimits<'_>> {
    let [permitted, excluded] = fields(&sequence(value)?, [0xa0, 0xa1])?;
    Some(NameLimits {
        permitted: trees(permitted)?,
        excluded: trees(excluded)?,
    })
}

pub(super) fn is_authority_identifier(value: &[u8]) -> bool {
    let read = || {
        let [_, issuer, serial] = fields(&sequence(value)?, [0x80, 0xa1, 0x82])?;
        if let Some(issuer) = issuer {
            every_name(all(issuer.body)?)?;
        }
        serial
            .is_none_or(|serial| is_integer(serial.body))
            .then_some(())
    };
    read().is_some()
}

/// Where a revocation list is.
pub(super) enum Place<'a> {
    Named(Vec<GeneralName<'a>>),
    /// Below the name of the issuer.
    Relative,
}
fn place(field: Element<'_>) -> Option<Place<'_>> {
    let one = field.only(0xa0)?;
    match one.tag {
        0xa0 => every_name(all(one.body)?).map(Place::Named),
        0xa1 => all(one.body).map(|_| Place::Relative),
        _ => None,
    }
}
/// `Some(None)` for a field that is not there.
fn optional<'a, T>(
    field: Option<Element<'a>>,
    read: impl FnOnce(Element<'a>) -> Option<T>,
) -> Option<Option<T>> {
    match field {
        Some(field) => read(field).map(Some),
        None => Some(None),
    }
}
/// A place where a certificate says its revocation list is.
pub(super) struct Point<'a> {
    pub place: Option<Place<'a>>,
    /// Without it, or with each of them, the list there speaks of every reason to revoke.
    pub some_reasons: bool,
    pub issuer: Option<Vec<GeneralName<'a>>>,
}
/// The bits of all eight reasons. The first bit has no meaning.
fn is_every_reason(field: Element<'_>) -> bool {
    matches!(field.body, [_, first, second, ..] if first & 0x7f == 0x7f && second & 0x80 != 0)
}
fn point(one: Element<'_>) -> Option<Point<'_>> {
    let [at, reasons, issuer] = fields(&one.parts(SEQUENCE)?, [0xa0, 0x81, 0xa2])?;
    let issuer = optional(issuer, |issuer| every_name(all(issuer.body)?))?;
    // reasons alone say nothing of a place
    if at.is_none() && issuer.as_ref().is_none_or(Vec::is_empty) {
        return None;
    }
    Some(Point {
        place: optional(at, place)?,
        some_reasons: reasons.is_some_and(|reasons| !is_every_reason(reasons)),
        issuer,
    })
}
pub(super) fn points(value: &[u8]) -> Option<Vec<Point<'_>>> {
    sequence(value)?.into_iter().map(point).collect()
}

/// What a revocation list says it speaks of.
#[derive(Default)]
pub(super) struct Scope<'a> {
    pub place: Option<Place<'a>>,
    pub only_peers: bool,
    pub only_authorities: bool,
    /// For some reasons only, for other issuers too, or for attribute certificates.
    pub partial: bool,
}
/// None also for a scope that says nothing, which there must not be.
pub(super) fn scope(value: &[u8]) -> Option<Scope<'_>> {
    let parts = sequence(value)?;
    let fields = fields(&parts, [0xa0, 0x81, 0x82, 0x83, 0x84, 0x85])?;
    let scope = scope_fields(fields)?;
    let says = scope.place.is_some() || scope.only_peers || scope.only_authorities || scope.partial;
    says.then_some(scope)
}

fn scope_fields(
    [at, peers, authorities, reasons, indirect, attributes]: [Option<Element<'_>>; 6],
) -> Option<Scope<'_>> {
    Some(Scope {
        place: optional(at, place)?,
        only_peers: flag(peers)?,
        only_authorities: flag(authorities)?,
        partial: flag(indirect)? | flag(attributes)? | reasons.is_some(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn lengths_and_optional_fields_are_read_in_order_or_not_at_all() {
        assert!(sequence(&[0x30, 3, 0x80, 1, 5]).is_some());
        assert!(sequence(&[0x30, 0x81, 3, 0x80, 1, 5, 0, 0]).is_some());
        for broken in [
            &[0x30, 4, 0x80, 1, 5][..],
            &[0x30, 0x80, 0, 0],
            &[0x30],
            &[],
        ] {
            assert!(sequence(broken).is_none(), "{broken:?}");
        }
        let long = [0x30, 0x84, 0xff, 0xff, 0xff, 0xff, 0];
        assert!(sequence(&long).is_none());
        let parts = all(&[0x82, 1, 1, 0x80, 0]).unwrap();
        assert!(fields(&parts, [0x82, 0x80]).is_some());
        assert!(fields(&parts, [0x80, 0x82]).is_none());
        assert!(fields(&parts, [0x82]).is_none());
    }
    #[test]
    fn integers_and_identifiers_have_one_form() {
        for (body, good) in [
            (&[][..], false),
            (&[0], true),
            (&[0, 5], false),
            (&[0, 0x80], true),
            (&[0xff, 0x80], false),
            (&[0xff, 5], true),
        ] {
            assert_eq!(is_integer(body), good, "{body:?}");
        }
        assert!(is_identifier(&[0x2a, 0x86, 0x48]));
        assert!(!is_identifier(&[0x2a, 0x80, 1]));
        assert!(!is_identifier(&[0x2a, 0x86]));
        assert!(!is_identifier(&[]));
    }
    #[test]
    fn a_scope_must_say_something_and_reasons_must_be_all() {
        assert!(scope(&[0x30, 0]).is_none());
        assert!(scope(&[0x30, 3, 0x81, 1, 0]).is_none());
        assert!(scope(&[0x30, 3, 0x81, 1, 0xff]).unwrap().only_peers);
        assert!(scope(&[0x30, 4, 0x83, 2, 1, 6]).unwrap().partial);
        assert!(points(&[0x30, 6, 0x30, 4, 0x81, 2, 1, 6]).is_none());
        let issued = |reasons: &[u8]| {
            let mut point = vec![0x81, u8::try_from(reasons.len()).unwrap()];
            point.extend(reasons);
            point.extend([0xa2, 3, 0x82, 1, b'a']);
            let size = u8::try_from(point.len()).unwrap();
            let value = [&[0x30, size + 2, 0x30, size][..], &point].concat();
            points(&value).unwrap()[0].some_reasons
        };
        assert!(issued(&[1, 6]));
        assert!(!issued(&[7, 0x7f, 0x80]));
    }
    #[test]
    fn a_tree_with_a_depth_is_not_whole() {
        let limits = |range: &[u8]| {
            let size = u8::try_from(range.len()).unwrap();
            let head = [
                0x30,
                7 + size,
                0xa0,
                5 + size,
                0x30,
                3 + size,
                0x82,
                1,
                b'a',
            ];
            let value = [&head[..], range].concat();
            name_limits(&value).map(|limits| limits.permitted[0].whole)
        };
        assert_eq!(limits(&[]), Some(true));
        assert_eq!(limits(&[0x80, 1, 0]), Some(true));
        assert_eq!(limits(&[0x80, 1, 1]), Some(false));
        assert_eq!(limits(&[0x81, 1, 5]), Some(false));
        assert_eq!(limits(&[0x80, 0]), None);
        assert_eq!(limits(&[1, 1, 0]), None);
    }
    #[test]
    fn names_have_the_tags_of_their_kinds() {
        assert_eq!(names(&[0x30, 3, 0x82, 1, b'a']).unwrap().len(), 1);
        for broken in [
            &[0x30, 2, 0x80, 0][..],
            &[0x30, 3, 0xa2, 1, b'a'],
            &[0x30, 4, 0xa0, 2, 6, 0],
            &[0x30, 4, 0xa4, 2, 5, 0],
            &[0x30, 3, 0x88, 1, 0x80],
        ] {
            assert!(names(broken).is_none(), "{broken:?}");
        }
        assert!(is_authority_identifier(&[0x30, 0]));
        assert!(!is_authority_identifier(&[0x30, 2, 0x82, 0]));
        assert!(!is_authority_identifier(&[5, 0]));
    }
}
