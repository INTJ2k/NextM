# Checking a host

Run this first when players can't connect. Stop the server, then from your
usual local server folder run `sixm-server check`. Put launch options first,
for example `sixm-server --config staging.toml check`.
No setup wizard runs. Missing default settings use flags and defaults;
a missing explicitly requested file is an error. Fix **broken** items
first. **Look at this** includes unknowns, not just failures.

## Can players outside reach it?

After the local checks, `check` tests the game port from outside and ends
with one line: either **Reachable from outside**, or **Not reachable:** the
likeliest reason **→** the exact fix. For example:

```
fine: this PC's address at home is 192.168.1.20 (what a forwarding rule points at)
fine: internet address found (not shown)
look at this: no router answered UPnP (off, or none)
broken: outside test: a knock from the public introducer did not get in

Not reachable: your router lets no one in on UDP 30120 → forward UDP (not TCP) port 30120 to this PC (192.168.1.20) in your router's settings, or turn on UPnP there and keep open_port = true
```

What it does, in order, on the UDP port in `bind` (the server must not be
running: they would share the port):

1. Asks a STUN server (Cloudflare's, then Google's) for the internet address
   this port has. The address is never printed, since hosts stream their
   screens.
2. With `open_port` on (the default), asks the router through UPnP to open the
   port, exactly as the server does at start, and closes it again afterwards.
   A router whose own internet address is a shared one (`100.64.x.x`), or
   another than the one STUN saw, means CGNAT; a private one means a second
   router in front of yours (double NAT).
3. Asks the public FasterMP introducer to knock at that port from a port it
   never wrote to. The knock only gets in if anyone outside could: it tests the
   router, the forwarding rule and the firewall together. The introducer only
   knocks at the address that asks, at most once per address every 10 seconds.

The verdicts and their fixes: forward the port, or turn on UPnP; a firewall
rule (on Windows, the `netsh advfirewall` command it prints, in a terminal run
as administrator); CGNAT, where forwarding can't help, so a UDP tunnel such as
playit.gg with its address as `public` under `[list]`, or a public IPv4 address
from your provider; double NAT, by forwarding on the outer router too or putting
the provider's modem in bridge mode.

The exit code is 0 when the knock got in, and 1 when it didn't or the test
couldn't run (for example an introducer on an older build, or a test from the
same address a moment ago), for use in scripts. `sixm-server check --local`
skips the outside test (no router, STUN or introducer) and exits 0. With a
`public` address (a tunnel or VPS) the outside test is skipped too: it covers
this PC's own address, not the tunnel's; join through the tunnel to confirm.

Type `check` alone in the server window for the actual UDP port and the
last automatic router result. A different port can explain a stale
forwarding rule. A mapping does not prove an outside join. The check
recognises direct and strict reports when visible in the usual status;
a mapping or public override may hide that information. The `check` typed in
a running server runs no outside test. The clock check catches implausible
years only.

Before startup, the local part briefly binds the numeric UDP endpoint and
releases it without sending anything. It skips names and automatic ports.
The outside test then binds it again for a few seconds.

Both commands read Windows Firewall through local Windows PowerShell
without elevation or edits. They report active profiles' firewall state
and look for an exact program path across all rules, even disabled,
outbound or blocking ones. An entry does not mean permission; no match
does not rule out a port rule or a different spelling of the same path.
If unavailable, check inbound UDP manually on the active network.

The disk check reads settings and bundled resource files only (local
relative paths, UTF-8, up to 128 KiB each; no links or parent paths).
Use a trusted local folder. It skips custom extras and ignores line-ending
differences. Changed files might be newer or customised; compare with
[clean defaults](updates.md) before replacing anything. The running
check reads disk settings for syntax and types, not for live values;
it compares the resource directory selected at launch.

Only the check lines are redacted. Normal server messages can appear
between them. Do not share the whole console.
