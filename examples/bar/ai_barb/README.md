# The full AI for Beyond All Reason

These are the texts (`texts/`) and parameters (`params.toml`) of an AI that plays a whole match of Beyond All Reason on its own.
[../README.md](../README.md) says how to let it play, how strong it is and where it fails.

## Where it comes from

It did not start from nothing. In November 2026 we converted BARb, the AI that comes with the game, at its "hard" level into Taclang. Everything since was built on this copy, step by
step: play, look at the games, find what lost them, change the texts, test the change. So the frame (how builders, factories and squads are
organised) still shows BARb's design in many places, while many of the rules for attack, for defence and for single units were added later.

Because it is a derivative of BARb, this folder is under the **GPL-2.0-only** ([COPYING](COPYING), [NOTICE](NOTICE)), unlike the language and our
own code beside it.

## How to read it

The texts are long. Do not read them from the first file to the last; follow the tree:

1. `texts/root.tacl`: the root. It holds the rules that guard every order, and starts the campaigns and the commander's own task
   (`commander.tacl`).
2. The campaigns: `economy.tacl` (what to build next), `builder.tacl` (who builds it), `factory.tacl` (what the factories make) and
   `military.tacl` (what the army does). The files that begin with the same word belong to that campaign.
3. `lib*.tacl`: the shared queries, for instance what is known about the enemy (`lib_enemy.tacl`).
4. `micro_*.tacl`: the small moves of single units in a fight.
5. `params.toml`: every number the texts use. The texts hold none themselves; a comment beside most of them says what they do.

If you are new to Taclang, read the starter AI ([../host/v0/](../host/v0/)) first: about 450 lines instead of more than 20,000.

## Changing it

Change a rule or a number, then let the checker read it (`play.py check`), then play. To find out why the AI did something, look into the match's
decision trace: it names the rule behind every order. [../README.md](../README.md) shows how.
