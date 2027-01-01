# nextm_doors

Doors, garages and gates of the city: opened and shut with the key for everyone at once, or locked for a job, a gang, an item or a code.

- `/door`: the door in front of you. If it isn't in `doors.luau`, it asks for the number `doorprobe 1` says in the F9 console.
- `/door <number>`: that door, when another one is nearer.
- `/doors`: all of them.

To make `/door` know more doors: `doorprobe 250` in the F9 console around the city, then `tools/doors-from-log.mjs`.

Needs `empty_world = true` in server.toml. 256 leaves at most. From XEL's xel_doors (LGPL-3.0-or-later).
