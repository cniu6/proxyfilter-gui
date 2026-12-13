use super::Problem;
use crate::i18n::problem as tr;
use proxyfiter_core::issue::Issue;

pub(super) fn describe(issue: Issue) -> Problem {
    match issue {
        Issue::ReversedPorts => Problem::new(tr::unclassified, "PF3010"),
        Issue::InvalidListener => Problem::new(tr::unclassified, "PF3012"),
        Issue::InvalidNode => Problem::new(tr::unclassified, "PF3030"),
        Issue::InvalidRule => Problem::new(tr::unclassified, "PF3031"),
        Issue::InvalidAction => Problem::new(tr::unclassified, "PF3032"),
        Issue::InvalidImport => Problem::new(tr::unclassified, "PF3003"),
    }
}
