//! Purpose: classify each analyzed protocol site and reject unreviewed gaps.
//! Called from: the final MIR pass after summaries converge.
//! Key details: stable identities include crate, body, source location and reason.

use super::*;
use rustc_hir::def_id::LOCAL_CRATE;

#[derive(Default)]
pub(super) struct Coverage {
    native: HashSet<(DefId, Span, DefId)>,
    sites: HashSet<(DefId, Span)>,
    failures: HashSet<(DefId, Span)>,
    unknown: BTreeSet<String>,
    gaps: HashSet<(DefId, Span)>,
}

impl Coverage {
    /// Repeated visits to the same site count once across paths.
    pub fn record(&mut self, id: DefId, span: Span) {
        self.sites.insert((id, span));
    }

    /// Record the resolved ABI target, including function values adopted by RAII.
    pub fn native(&mut self, caller: DefId, span: Span, callee: DefId) {
        self.native.insert((caller, span, callee));
    }

    /// Keep a violation even if another path verified the same operation.
    pub fn fail(&mut self, id: DefId, span: Span) {
        self.record(id, span);
        self.failures.insert((id, span));
    }

    /// Unknowns cannot silently pass when a new call or projection appears.
    pub fn gap(&mut self, tcx: TyCtxt<'_>, id: DefId, span: Span, reason: &str) {
        self.record(id, span);
        self.gaps.insert((id, span));
        let loc = tcx.sess.source_map().lookup_char_pos(span.source_callsite().lo());
        self.unknown.insert(format!(
            "{}\t{}\t{}:{}\t{}",
            tcx.crate_name(LOCAL_CRATE),
            tcx.def_path_str(id),
            loc.line,
            loc.col_display,
            reason
        ));
    }

    /// Require one concrete review justification per exception.
    pub fn finish(self, tcx: TyCtxt<'_>) {
        let mut allowed = BTreeSet::new();
        for row in include_str!("../../unknown.tsv")
            .lines()
            .filter(|l| !l.is_empty() && !l.starts_with('#'))
        {
            let Some((key, why)) = row.rsplit_once('\t') else {
                tcx.dcx().err("invalid Memoir baseline");
                continue;
            };
            if why.trim().is_empty() || key.split('\t').count() != 4 || !allowed.insert(key) {
                tcx.dcx().err("invalid or duplicate Memoir baseline");
            }
        }
        if let Ok(mode) = std::env::var("MEMOIR_REPORT") {
            let mut verified = BTreeMap::new();
            for &(id, span) in &self.sites {
                if !self.failures.contains(&(id, span)) && !self.gaps.contains(&(id, span)) {
                    *verified.entry(tcx.def_path_str(id)).or_insert(0usize) += 1;
                }
            }
            let krate = tcx.crate_name(LOCAL_CRATE);
            // Adding a row to the HIR inventory cannot hide a missing MIR edge.
            let mut actual = BTreeMap::new();
            for (caller, span, callee) in &self.native {
                if !self.failures.contains(&(*caller, *span)) && !self.gaps.contains(&(*caller, *span)) {
                    *actual
                        .entry((tcx.def_path_str(*caller), tcx.def_path_str(*callee)))
                        .or_insert(0usize) += 1;
                }
            }
            for row in include_str!("../../inventory.tsv").lines().skip(1) {
                let fields = row.split('\t').collect::<Vec<_>>();
                let [variant, name, caller, "ffi", target, n, _] = fields.as_slice() else {
                    continue;
                };
                if *name != krate.as_str()
                    || (*variant != "both" && *variant != mode)
                    || !protocols::RULES.iter().any(|r| r.0 == *target && r.2 != "local")
                {
                    continue;
                }
                let symbol = target.split('(').next().unwrap();
                let found = actual
                    .get(&(caller.to_string(), symbol.to_owned()))
                    .copied()
                    .unwrap_or_default();
                if found < n.parse::<usize>().unwrap_or(usize::MAX) {
                    tcx.dcx().err(format!(
                        "[memoir-coverage] {caller} -> {symbol} expected {n} ABI uses, verified {found}"
                    ));
                }
            }
            let mut floors = BTreeMap::new();
            for row in include_str!("../../coverage.tsv")
                .lines()
                .filter(|r| !r.starts_with('#'))
            {
                let fields = row.split('\t').collect::<Vec<_>>();
                let [variant, name, body, n] = fields.as_slice() else {
                    tcx.dcx().err("invalid coverage row");
                    continue;
                };
                if !matches!(*variant, "both" | "default" | "curl")
                    || !matches!(*name, "elephc_magician" | "elephc_memoir" | "elephc")
                    || n.parse::<usize>().unwrap_or(0) == 0
                {
                    tcx.dcx().err("invalid coverage floor");
                    continue;
                }
                if (*variant == "both" || *variant == mode)
                    && *name == krate.as_str()
                    && floors.insert(*body, n.parse::<usize>().unwrap()).is_some()
                {
                    tcx.dcx().err("duplicate coverage floor");
                }
            }
            if matches!(krate.as_str(), "elephc_memoir" | "elephc_magician") && floors.is_empty() {
                tcx.dcx().err(format!("missing coverage inventory for {krate}"));
            }
            for (body, n) in floors {
                if verified.get(body).copied().unwrap_or_default() < n {
                    tcx.dcx().err(format!(
                        "[memoir-coverage] {krate} {body} expected at least {n} verified sites"
                    ));
                }
            }
            for (name, count) in verified {
                eprintln!("memoir-site\t{}\t{}\t{count}", tcx.crate_name(LOCAL_CRATE), name);
            }
        }
        for site in self.unknown {
            eprintln!("memoir-gap\t{site}");
            if !allowed.contains(site.as_str()) {
                tcx.dcx().err(format!("[memoir-unknown] {site}"));
            }
        }
        let unknown = self.gaps.difference(&self.failures).count();
        let violations = self.failures.len();
        eprintln!(
            "memoir-coverage {} verified={} violation={violations} unknown={unknown}",
            tcx.crate_name(LOCAL_CRATE),
            self.sites.len() - unknown - violations
        );
    }
}
