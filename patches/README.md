# patches

`0001-meter-before-log.patch` applies to [MidTermDev/lean-Solana-client](https://github.com/MidTermDev/lean-Solana-client) at v0.14.0 (`f9d80c0`) and v0.16.0 (`2c2c7e8`).

```
cd lean-Solana-client
git apply ../quorum/patches/0001-meter-before-log.patch
make test
```

the patch contains lines of leansol's source, so it is covered by leansol's license, a copy of which is in `LICENSE` here. everything outside this folder is covered by the license at the repository root.
