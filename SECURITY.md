# Security

Please report a way around the checks in private, through **Security > Report a vulnerability** on GitHub, if it is
offered there. Otherwise open an issue that only asks for a private contact, without the details.

These count as vulnerabilities:

- `datapuzz run` takes over a change that no piece names, that `datapuzz.json` forbids, or that lands outside the project;
- `check` accepts a wrong signature, a changed record or a quote that is not in its file;
- a piece makes datapuzz read, show or change a file outside the project;
- with `--container`, a proof reaches the network or changes a file of yours;
- text from a piece controls the terminal, or a CI system takes it for a command;
- a command from a piece or from `datapuzz.json` runs although nobody allowed it.

The section *Limits* in the [README](README.md#limits) lists what datapuzz does not promise. Only the newest version
gets fixes.
