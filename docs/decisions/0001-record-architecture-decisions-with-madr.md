---
status: accepted
date: 2026-12-16
decision-makers: olistrik
---

# Record architecture decisions as MADR 4.0.0 files

## Context and Problem Statement

jailbrewed starts with the RAPT Pill, and more RAPT devices can follow. Many choices so far came from tests on the hardware and from options that failed: a GravityMon port, `no_std` Rust, ESP-IDF v5.4.1. Without a record, a later contributor (a person or an LLM agent) does not know why a choice was made, and can try a rejected option again.

How do we record decisions so that the reason and the rejected options stay next to each decision?

## Decision Drivers

* A decision must keep its reason and its rejected options, because the reason is what stops a later change from undoing it.
* A reader must find the relevant decisions without reading all of them.
* A changed decision must leave a visible history instead of an edited paragraph.
* The format must be a known standard, so no custom rules are needed.

## Considered Options

* Record decisions as MADR 4.0.0 files in `docs/decisions/`, with an index
* Record decisions as Nygard style ADRs
* Keep decisions in the README files and `HARDWARE.md`

## Decision Outcome

Chosen option: "MADR 4.0.0 files in `docs/decisions/`, with an index", because each decision becomes a small file that a reader opens on demand, the index lets them choose by title and summary, and MADR has fields for the options considered and the consequences.

Rules:

* One decision for each file, named `NNNN-short-title.md` with a four digit number that is never reused.
* Copy `adr-template.md` for a new ADR. Remove the optional parts that a decision does not need.
* An accepted ADR is not rewritten to change the decision. Write a new ADR, set the old status to `superseded by ADR-NNNN` and set the new one to `accepted`. Fix typos and add links in place.
* A decision that is still open is an ADR with status `proposed`.
* Every ADR has a line in `docs/decisions/README.md`: number, title, status and one sentence that says what was decided.
* Hardware facts go in the `HARDWARE.md` of each device, not in an ADR. An ADR can link to them.

### Consequences

* Good, because the reason and the rejected options stay next to the decision.
* Good, because a reversal shows as a new ADR and not as a silent edit.
* Bad, because every decision needs a file and an index line. Nothing checks the index yet.

### Confirmation

Review checks that a change which settles or reverses a design question comes with an ADR and an index line.

## Pros and Cons of the Options

### Record decisions as Nygard style ADRs

* Good, because the format is the shortest.
* Bad, because it has no place for the options that were rejected.

### Keep decisions in the README files and `HARDWARE.md`

* Good, because it needs no new files.
* Bad, because decisions mix with instructions and facts, and a change edits text in place, so the history is lost.

## More Information

* MADR 4.0.0: <https://adr.github.io/madr/>
* The same rules are used in homewire-rs (its ADR 0001).
