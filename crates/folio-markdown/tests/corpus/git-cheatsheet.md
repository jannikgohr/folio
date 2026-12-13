# Git cheat sheet

Things I look up more than once.

## Undo

| I want to… | Command |
|:--|:--|
| unstage a file | `git restore --staged <file>` |
| throw away local changes | `git restore <file>` |
| change the last commit message | `git commit --amend` |
| undo the last commit, keep changes | `git reset --soft HEAD~1` |
| find a lost commit | `git reflog` |
| log with a pipe in the format | `git log --format='%h \| %s'` |

## Branches

```bash
# rename the current branch
git branch -m new-name

# delete branches that are merged into main
git branch --merged main | grep -v '^\*\|main' | xargs -r git branch -d
```

## Rebase

1. `git fetch origin`
2. `git rebase origin/main`
3. on conflict:
   ```sh
   git status
   $EDITOR the/file
   git add the/file
   git rebase --continue
   ```
4. `git push --force-with-lease`

> [!caution] Force push
> Only `--force-with-lease`, never plain `--force` on a shared branch.

## Search

- `git log -S'needle'`: commits that added or removed *needle*
- `git log -G'regex'`: same, with a regex
- `git grep -n 'TODO' -- '*.rs'`
- `git bisect start BAD GOOD`, then `git bisect run ./test.sh`

## Config I always set

~~~ini
[pull]
    rebase = true
[rerere]
    enabled = true
[diff]
    algorithm = histogram
~~~

Escapes I keep forgetting: a literal \* in a commit message is fine, but in Markdown it needs the
backslash. Same for \_, \#, \[ and \`.
