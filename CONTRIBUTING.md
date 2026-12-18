# Changing chos

**No licence has been chosen yet.** You can read the code, report problems and suggest ideas. Please ask in [Discussions](https://github.com/chrisholloway5/chos/discussions) before you write code: without a licence, we can't simply accept it.

| You want to | Go to |
|---|---|
| Report something that is wrong, or suggest an idea | [Issues](https://github.com/chrisholloway5/chos/issues/new/choose) |
| Report a security hole | [The private form](https://github.com/chrisholloway5/chos/security/advisories/new). Read [SECURITY.md](SECURITY.md) first |
| Ask a question | [Discussions](https://github.com/chrisholloway5/chos/discussions) |

## How a change gets in

1. Make a branch, and open a pull request to `main`.
2. GitHub checks it. **It has no graphics card,** so also run `./check.sh` on a PC that has one, if the change can affect what runs there.
3. When all checks pass, the owner decides whether to merge it. GitHub refuses a change to `main` that hasn't passed them. Nobody can delete `main` or replace its history while that rule is on.

## Rules for the code

- **Read first:** [design rules](docs/design-rules.md), and the page about the part you change.
- **Code that runs on the card** asks for no memory while running, has a fixed size for everything, and a limit for every step.
- **Trust nothing that comes in.** Copy it once, check it, then use it.
- **A new test must be able to fail.** Put the mistake back in and see it caught.
- **Nothing fake.** What doesn't work yet isn't shown, and the documents say so.
- **Plain words,** in the code, the documents and on the screen.
- **No code copied from Linux.** Its licence would then apply to chos too.
