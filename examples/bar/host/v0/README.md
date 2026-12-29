# v0: a first Taclang AI for Beyond All Reason

**A starting point, not a tuned AI.** These texts play Armada with a plain plan written from general real-time strategy
sense: take metal, make energy, build a factory, expand with constructors, gather an army and attack in waves of a set
size, defend the base, spend a full bank. Every number is a parameter in `params.toml`, untuned. They exist so that the
improvement process (the repository's README, "The improvement process") has a version 0 to improve on.

| File | What it holds |
| --- | --- |
| `facts.tacl` | the facts these texts mark (a spot someone is on the way to, a unit in an attack wave, ...) |
| `classes.tacl` | the unit and infrastructure classes these texts run by another class's logic, or by none |
| `queries.tacl` | the shared quantities: the enemy's base, the rally point, the type choices, counts |
| `loops.tacl` | the loop tree: the root and four campaigns (opening, economy, army, defence) |
| `opening.tacl` | the commander's opener: extractors, energy, the first factory |
| `economy.tacl` | constructors and expansion, energy, spending the bank, helping the factory |
| `army.tacl` | production, the rally point, gathering, attack waves, hunting |
| `defence.tacl` | defending the base, towers, the commander's safety |
| `params.toml` | every number the texts read (`bar.*`) and the host's own (`host.*`) |

The binding they are written in is `../bar.tacl`; the host is `../main.rs`.
