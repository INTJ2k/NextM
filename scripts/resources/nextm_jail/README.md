# nextm_jail

Sentences for NextM servers. The police send someone in handcuffs to jail with `/jail [player] <minutes> <reason>`; only the time
they play counts. `/unjail` lets them out, `/jailtime` says what is left. Needs `nextm_core`, and `nextm_jobs` for the handcuffs.

```text
/place add jail main
/place add jail_exit main
```

Settings and every text are in `config.luau`. `restart nextm_jail` after a change.
[Documentation](../../docs/addons/nextm_jail.md)
