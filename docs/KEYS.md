# The key file

The game's programs are encrypted. Opening them takes two things that Friends of Duty does not come with and will not
help you find:

- **your licence** for the game, a 16-byte `.rap` file, given with `--rap`;
- **the console's keys**, in a text file, given with `--keys`.

The key file has these names. Values are hexadecimal; spaces, upper and lower case do not matter, and `#` or `;` begins a
comment. Other names are ignored.

```
[pkg]
key = (32 digits)

[rap]
key  = (32 digits)
pbox = (32 digits)
e1   = (32 digits)
e2   = (32 digits)

[npdrm]
klic_key  = (32 digits)
klic_free = (32 digits)

[self.npdrm.1]
erk = (64 digits)
riv = (32 digits)
```

If a key is missing or has the wrong length, the exporter names it. It never prints a value.

Keep the file to yourself. Never add it, or a licence, to this repository or to a bug report.
