# Acceptance matrix

`cargo test --test suite acceptance:: -- --nocapture` runs every entry of `tests/fixtures/acceptance.json` and
compares this table with the result. Expected values come from the fixture file. "Modeled" means that
the check ran against the simulated host; it says nothing about TouchDesigner or a deployed server.

| ID | Stage | Case | Evidence |
|---|---|---|---|
| F01 | A0 | schema | offline |
| F02 | A1 | CST round trip with Cyrillic comment and CRLF | offline |
| F03 | A4 | Signal used for static loop count | offline |
| F04 | A4 | cube uses one envelope in two dimensions and glow | offline |
| F05 | A4 | cube coefficient 2.2 to 2.4 with fixed graph and compatible adapter | offline |
| F06 | A3 | new plan after acknowledged read-back | modeled, live pending |
| F07 | A3 | revision advanced before apply | modeled, live pending |
| F08 | A5 | same parameter changed on both sides | offline |
| F09 | A5 | restore depth then edit template | offline |
| F10 | A5 | pin equals base | offline |
| F11 | A5 | independent input slots | offline |
| F12 | A3 | disconnect after write, no acknowledgement | modeled, live pending |
| F13 | A6 | instantaneous cycle inside SCC with another delayed edge | offline |
| F14 | A6 | next=(0.5*prevB,0.5*prevA) | offline |
| F15 | A2 | native denies new raw Python expression | offline |
| F16 | A7 | GLSL uniform is a numbered block of its operator, whatever the operator | offline |
| F17 | A7 | only evaluated value of expression changed | offline |
| F18 | A7 | external Python text changed by both authors | offline |
| F19 | A8 | twice(lag) with macro let and caller variable shared | offline |
| F20 | B1 | manual edit on ambiguous CSE node | offline |
| F21 | A2 | stage and stage_after on current profile | offline |
| F22 | A3 | same request ID and same hash after acknowledgement | modeled, live pending |
| F23 | A3 | same request ID and different hash | modeled, live pending |
| F24 | A3 | replace scale1 with another object of same name | modeled, live pending |
| F25 | A3 | manual edit gain before fresh apply | modeled, live pending |
| F26 | A3 | partial batch or read-back mismatch after first mutation | modeled, live pending |
| F27 | A3 | stale session or unconfirmed owner | modeled, live pending |
| F28 | A3 | probe constant 0.25 with gain 2 then 3 | live pending |
| F29 | A4 | two named calls to envelope with same local key | offline |
| F30 | A4 | direct or mutual defn recursion | offline |
| F31 | A4 | e=1 in cube | offline |
| F32 | A4 | lag pulse CPU only | offline |
| F33 | A5 | Set(2) then release then manual edit | offline |
| F34 | A5 | source equals earlier unpinned override | offline |
| F35 | A7 | rewrite DAT with unknown consumers | offline |
| F36 | A3 | import into occupied root | modeled, live pending |
| F37 | A3 | unobservable runtime handle in MCP only | modeled, live pending |
| F38 | A3 | ambiguous post-write timeout | modeled, live pending |
| F39 | A6 | conflicting unordered external effects | offline |
| F40 | A4 | two for binders same numeric keys | offline |

F28 stays open until `scripts/windows-conformance.py` has been carried out. The test
`scalar_sanity_for_the_stage_example` computes 0.5 and 0.75 in the CPU model. It does not count as F28.
