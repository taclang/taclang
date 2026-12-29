# Licence of this folder: GPL-2.0-or-later

Everything in this folder (`ingame/`) is licensed under the **GNU General Public License, version 2 or (at your option)
any later version**. The licence text is in [COPYING](COPYING).

This is different from the rest of the Taclang repository (MIT OR Apache-2.0), and on purpose:

- The files here run **inside** Beyond All Reason: a game archive (`modinfo.lua`) that depends on the game, two LuaUI
  widgets (`LuaUI/Widgets/`) loaded by the game's widget handler in the Recoil engine, and one gadget
  (`LuaRules/Gadgets/`). The engine is GPL-2.0-or-later and the game's code is GPL-2.0, so this part is licensed to match
  them.
- Nothing here is copied from the engine or the game. The widgets only call the engine's documented Lua interface
  (`Spring.*`, `UnitDefs`, LuaSocket) and read values BAR publishes for every Lua script (such as the metal spot list in
  the game rules parameters `mex_count`, `mex_x<i>`, `mex_z<i>`, `mex_metal<i>`).
- The **Taclang host** (the program that decides the orders) is a separate process that talks to the bridge widget over
  a local TCP socket using the documented message format ([../PROTOCOL.md](../PROTOCOL.md)). Its own code is under MIT
  OR Apache-2.0; it also builds in tables made from the game's unit files, which are under the GPL, so a built host is
  under the GPL as a whole (see [../README.md](../README.md)). The Taclang language crate alone is not.

SPDX-License-Identifier: GPL-2.0-or-later
