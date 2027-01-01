NextM Server
============

Start it
--------
1. Unpack the whole zip into a folder of its own (D:\NextM-Server, say).
2. Open NextM-Server.exe. The control panel opens in your browser.
   It didn't? Copy the link written in the window.
3. Type a name, pick the kind of server and who can join, and make your account.
That is all. Leave the window open.

The database is built in: there is nothing else to install.

Control panel
-------------
  http://127.0.0.1:30190
Players (warn, kick, ban), console, scripts, backups, settings, and an account with
a role for each of your team:
  owner       everything
  admin       everything but the team and restoring backups
  moderator   warn, kick, ban, announce
  viewer      looks only
It opens on the server's own PC only. Don't open it to the internet without a VPN.
Owner's password lost? Close the program, move panel.json out of the folder, open it again.

Newer scripts
-------------
The server updates itself. The roleplay scripts change when you press "Update scripts" in
the panel. A file you changed stays as it is, and the new one goes to scripts-new.
A copy is kept in scripts-backup first: the same page takes you back to it.

On a VPS
--------
It must run Windows. Connect by remote desktop, do the same, pick "A VPS" and type its
address. Open UDP port 30120 in the host's firewall.

Letting friends outside your home in
------------------------------------
It asks your router to open the port by itself (UPnP). If they can't get in, forward
UDP port 30120 to this PC on your router. Then press "Copy invite" in the panel: your
friend types it into F9 in the game.

Files
-----
  server.toml    the server's settings
  resources\     its scripts, one folder each
  data\          the database and its backups

Important
---------
Never give anyone server.key, server.cert or panel.json.
Copy the whole folder before any big change.

The engine (nextm-engine.exe) is free software under GPL-3.0-or-later:
see LICENSE-ENGINE.txt and NOTICE.md.
