# Changelog

What changed in rc-git, newest first. Help ▸ Changelog shows this file in the app.

## 2026-12-23

### Added

- Help ▸ rc-git Help opens the README in your browser, and the app menu has the standard macOS
  Services submenu.

- `rc-git render` can draw more of the app: `--view changes` shows the change list with the first
  file's diff, `--commit <rev>` shows a commit's diff in History, and `--dark` uses the dark theme.

### Changed

- The toolbar's button that goes back to the default branch shows a branch with an arrow, no
  longer an Undo arrow, and with View ▸ Compact Layout on it is named "Default Branch".

- The denser layout in the View menu is now named Compact Layout. If you had it on, it stays on.

- The View menu says what the command does now: Hide Sidebar or Show Sidebar, and Exit Full
  Screen while the window is in full screen.

- Open Recent Repository… (⌃R) moved into the File ▸ Open Recent submenu, so the File menu has
  one entry for recent repositories.

- View ▸ Side-by-Side Diff stays in the menu while Compact Layout is off, greyed out, instead of
  disappearing.

### Fixed

- Hiding the sidebar, expanding the diff or leaving Changes while the change list or the commit
  message had the keyboard no longer greys out the window's menu commands and shortcuts, such as
  Show Sidebar and Fetch, until you click in the window.

- The search line in History and the find bar in Files say "1 match" and "1 commit" when there is
  only one.

- With View ▸ Compact Layout on, the author square in History shows one letter for a Chinese,
  Japanese or Korean name, so it no longer spills out, and skips an ending such as Jr. or III:
  "John Smith Jr." is JS.

- Long branch names in the sidebar are cut in the middle, so branches that start the same can be
  told apart. Point at a cut name to see all of it.

- A long path in a list of changed files is cut before the file name, not through it. Point at
  the path above a diff to see all of it.

- With View ▸ Compact Layout on, a long branch name in the toolbar is cut in the middle with an
  ellipsis, and the ▾ after it stays.

## 2026-12-22

### Added

- Each GitHub release now has `RCGit-<version>.dmg`, signed and notarized like the app: open it
  and drag RCGit to Applications. The zip stays for the in-app updater.

- The Changes list takes the keyboard once you click it or Tab to it: the up and down arrows
  move and show each file's diff, Shift extends the selection, Left and Right fold and unfold
  folders, Space ticks or unticks the selected files, and Delete asks to discard them.

- The Repository menu has Commit (⌘Return), Tick All, Untick All, Stash Changes… and Discard All
  Changes… for Local Changes. Each is grey while it cannot run.

### Changed

- With View ▸ Compact Layout on, History of all branches or of the checked-out branch puts your
  work first: the checked-out branch takes the graph's first column and color, and the Uncommitted
  Changes row is on top, with a line down to `HEAD`. Other branches are drawn beside it, still
  sorted by date, even when their commits are newer.

- With View ▸ Compact Layout on, a History row shows fewer branch labels, so the commit title has
  room: a branch and its remote branch on the same commit are one label with a cloud, and
  `origin/HEAD` no longer has its own. Point at the label to see every name.

- With View ▸ Compact Layout on, the top of the sidebar in Files and Changes names the working
  tree and its branch on one row, cut with an ellipsis when long. Point at it for the full name.

- With View ▸ Compact Layout on, the toolbar's button names (Fetch, Pull, Push, Stash, Branch,
  Default Branch, Sync) are smaller, so the repository name beside them stands out.

- Diffs are easier to read: changed lines keep the normal text color on a stronger green or red
  band with only the + or - sign colored, line numbers are darker, and each hunk starts with a
  bar naming its lines, such as "Lines 52-58", instead of `@@ -52,6 +52,7 @@`. In Changes, point
  at that bar and click Discard Hunk… to throw the hunk away.

- When a line was edited, its diff marks the words that changed inside the removed and the added
  line, side by side too.

- With View ▸ Compact Layout on, the Changes list looks like History: larger file names, blue tick
  boxes, bigger status letters, the sidebar's heading style, and stashes that fill blue when
  picked. Its own Fetch, Pull and Push row is gone, as the toolbar has the same buttons.

- Untracked files are marked `?` in Changes, as `git status` marks them, no longer `U`, which
  git uses for a merge conflict. `rc-git dump` prints `?` for them too.

- In Changes, the Commit button and ⌘Return do nothing until you type a commit message, where
  they used to open an alert.

### Fixed

- With View ▸ Compact Layout on, Files shows how many files changed beside Local Changes, and the
  toolbar's Stash works there. The count was "-" and Stash was grey until you opened History or
  Changes.

- With View ▸ Compact Layout on, the branch line and the commits to push or pull above the diff in
  Local Changes show in full. They were cut to half their height, with a blank gap under them.

## 2026-12-21

### Added

- With View ▸ Compact Layout on, History shows an "Uncommitted Changes" row right above the commit
  `HEAD` is on when files changed on disk, even when a newer branch's commits sit above it, with a
  hollow dot joined to that commit in the graph. It shows the three most common file types with
  their file counts (`rs 14`, `md 3`), then "+N more" for the rest. Click it, or move to it with
  the arrow keys, to see the changed files and their diffs under the list without leaving History,
  under one bar that names the change count. Click a commit to go back to it.

- With View ▸ Compact Layout on, History takes Home and End to jump to the first and last loaded
  commit, Page Up and Page Down to move one screen, and Return to browse the selected commit's
  files, as a double-click does.

- With View ▸ Compact Layout on, right-click the Uncommitted Changes row in History for Commit…
  (opens Local Changes), Stash Changes, and Discard All Changes…, which asks before it throws
  any change away.

- With View ▸ Compact Layout on, the sidebar's branch tree takes the keyboard once you click it:
  Up and Down move through the rows and show the branch you land on, Left and Right fold and
  unfold a section or folder, and Return checks out the branch, as a double-click does. Tab
  moves between the sidebar and the History list. The selected row turns blue while the
  sidebar has the keyboard.
- rc-git ships as a download: each GitHub release has `RCGit-<version>.zip`, signed with a
  Developer ID and notarized by Apple, so it opens without a Gatekeeper warning.
- A downloaded copy keeps itself up to date. It checks for a newer release 10 seconds after
  launch and once a day, and a banner offers Update; rc-git then downloads the release, checks
  that it is signed by rc-git's team and notarized, installs it and relaunches with your tabs
  once nothing is in progress. The app menu's Check for Updates… asks at any time, and
  Settings ▸ Updates turns the automatic checks off.

### Changed

- With View ▸ Compact Layout on, History's branch and tag labels are slimmer and sit closer
  together, and the columns have more room between them.
- With View ▸ Compact Layout on, the selected row in History and in the Changes file list is blue
  with white text while that list has the keyboard, and turns grey when you click elsewhere, as
  in Finder and Mail.
- With View ▸ Compact Layout on, the toolbar's Pull and Push keep their labels and show the
  commit count in a small blue badge instead ("Pull 1 Commit" no longer widens the button), so
  the repository title stays put. Back to Default Branch and Sync are labeled "Default" and
  "Sync" there too.
- With View ▸ Compact Layout on, History's search bar stays hidden until you press ⌘F (Edit ▸
  Find) or View ▸ Search Commits (⇧⌘F), giving the commit list more room. Escape clears the search
  and hides the bar again.
- With View ▸ Compact Layout on, the search bar's Message and Author choice is one Mac-style
  segmented control with two equal halves.

- With View ▸ Compact Layout on, History's Commit column shows the short hash in the system font
  with even-width digits, in a narrower column, so it matches the text beside it.

- With View ▸ Compact Layout on, a History row sets the commit title in the same 12 pt size as its
  author, commit and date, so the whole row sits on one line of text.

- With View ▸ Compact Layout on, the author initials in History and the commit header are larger
  (9 pt letters in a 16 pt square), so two letters read clearly.

- With View ▸ Compact Layout on, History's graph draws thicker lines and larger commit dots with a
  thin ring around each dot, so the graph reads as well as the text beside it.

- With View ▸ Compact Layout on, History's branch and tag label text is a shade darker in light
  mode and lighter in dark mode, so every label reads at 4.5:1 or better against its tint.

- With View ▸ Compact Layout on, list rows (History, Changes, the sidebar's refs, stashes and pull
  requests) no longer tint under the mouse pointer, as in Finder; buttons still do.

- With View ▸ Compact Layout on, the mouse pointer stays an arrow over sidebar rows, pull request
  rows and the ref banner; the pointing hand shows over links only, as on the Mac.

- With View ▸ Compact Layout on, window tabs share the whole width of a slimmer tab strip with
  their titles centered, as in Safari, instead of sitting in narrow boxes on the left.

- With View ▸ Compact Layout on, the content area runs flat to the window's right and bottom edges
  instead of floating as a rounded card, with one thin line between it and the sidebar, as in
  Finder.

- With View ▸ Compact Layout on, a branch row in the sidebar writes how far it is ahead of or
  behind its upstream arrow first (`↑3 ↓1`), the same way as everywhere else.

- With View ▸ Compact Layout on, the sidebar section names (Branches, Remotes, Tags) are 11 pt
  semibold in the secondary text color, as in Finder, so they no longer look like disabled rows.

- With View ▸ Compact Layout on, the sidebar draws branch, remote, tag and folder icons in one
  grey, as in Finder; only the branch you are on keeps a blue icon.

- With View ▸ Compact Layout on, the sidebar highlights one row at a time: All Commits, or the
  branch you clicked in History, never both, and Working Tree no longer lights up beside them.
  The branch you are on keeps its bold name and check mark. Click All Commits to go back from a
  branch to the commits of the branch you are on.

- With View ▸ Compact Layout on, Local Changes, All Commits and Files in the sidebar have icons
  like the rows under them, so their names line up with the Working Tree row.

- With View ▸ Compact Layout on, the sidebar no longer repeats the folder and branch name at its
  top: the toolbar already shows them. How far the branch you are on is ahead of or behind its
  upstream and the main branch now shows when you hold the pointer over that branch in the
  sidebar.
- A build made from a checkout is now "rc-git dev", with its own settings and tabs apart from
  a downloaded copy, so both can be installed side by side. The first launch after this change
  starts with no saved tabs.

### Fixed

- In History, branch and tag labels no longer spill over the Author column when the Message
  column is narrow; they are cut off at its edge.
- Switching tabs, or opening a repository in a new tab, no longer draws the window at half or
  double size with black around it when a 1x and a Retina display are both connected.

## 2026-12-20

### Added

- `rc-git ahead-behind <repo> <rev> <rev>` prints how many commits each side has that the other
  lacks, like `git rev-list --left-right --count`. It reads at most 10 000 commits
  (`--max-scan`) and marks a count it could not finish with a trailing `+`.
- View ▸ Compact Layout switches on a denser layout with labeled toolbar buttons, and View ▸
  Compact Layout again switches it off. It is off by default, and the app remembers the choice.
- With View ▸ Compact Layout on, the top of the sidebar shows the worktree you are in: its folder
  (tagged "worktree" for a linked worktree), the branch, how many commits it is ahead of and
  behind its upstream and the remote's main branch.
- With View ▸ Compact Layout on, three rows under the worktree switch the window: Local Changes,
  with how many files changed, opens Changes, All Commits opens History, and Files opens Files.
  The row of the view showing is highlighted.
- With View ▸ Compact Layout on, each local branch in the History sidebar shows how many commits
  it is ahead of (`2↑`) and behind (`1↓`) its remote branch, and nothing when they match.
  Counts over 99 show as `99+`.
- With View ▸ Compact Layout on, Changes lists above the diff the commits not pushed to the
  upstream and the commits on the upstream and on the remote's main branch you have not
  pulled yet, with title, author, short hash and date, the newest 50 of each. Click a
  heading to fold its list.
- With View ▸ Compact Layout on, a line at the top of Changes names the branch and how far it is
  from its upstream and the remote's main branch, as in "↑2 ↓0 upstream  ↑2 ↓1 origin/main".
- With View ▸ Compact Layout on, a diff can show side by side: old lines and numbers on the left,
  new on the right, removed and added lines paired up and a muted fill on the shorter side.
  Pick it with the Unified / Side by side buttons above the diff, View ▸ Side-by-Side Diff or
  ⇧⌘D, in History and in Changes; the app remembers the choice. Selecting and copying text,
  and wrapping long lines, still need the unified view.
- In History's Commit tab, drag the line between the commit details and its changed files to
  resize them; the app remembers the width.

### Changed

- With View ▸ Compact Layout on, rows are denser, 20 points tall at Actual Size: the sidebar's
  branches, tags and tasks, the History commit list, the changed files and the Files tree.
- With View ▸ Compact Layout on, the History list reads in a new order: the message first, then
  the author with a colored initials square, the short hash, and the date as "15 Dec 2026 at
  01:41".
- With View ▸ Compact Layout on, the window tab strip always shows, even with one tab open.
- With View ▸ Compact Layout on, the toolbar has labeled Fetch, Pull, Push and Stash buttons on
  the left, the repository and current branch in the middle (click it to go to a branch, as ⌘B
  does), and Branch, Back to Default and Sync on the right. Branch creates a new branch from the current one. The Files / History / Changes switch, back and forward
  and All Branches leave the toolbar; the sidebar rows, the menus and their shortcuts still
  work.
- With View ▸ Compact Layout on, the line over a commit's Changes tab starts with the author's
  initials square and adds the date, as "15 Dec 2026 at 01:41". A title ending in a pull
  request number such as "(#61)" makes that number a link that opens the pull request, when
  the sidebar lists the repository's pull requests.
- With View ▸ Compact Layout on, the changed files in History, Changes and a pull request's
  Changes show their status letter in a small colored square: green for added or untracked,
  orange for modified, red for deleted, blue for renamed.
- With View ▸ Compact Layout on, Changes groups the changed files in folders, as History's
  commit files already do, until you pick List or Tree yourself.

### Fixed

- In History's Changes tab, the diff opens at its usual share of the tab beside the file list
  until you drag the divider. Before, it took its share of the whole window, so the file list
  opened squeezed to its narrowest.
- View ▸ Show Hidden Files (⇧⌘.) and View ▸ Wrap Lines switch back and forth every time, even
  when rc-git cannot save the choice. Before, the second press after a failed save seemed to
  do nothing.

## 2026-12-14

### Fixed

- Selected text in a file's Source view and in a diff is easy to see again. The highlight was
  drawn at a third of the theme's selection color and was hard to make out.

## 2026-12-12

### Added

- Select text in a diff by dragging across it, from any character to any other, across lines;
  Shift-click extends the selection. Edit ▸ Copy (⌘C) copies just the code: no line numbers,
  no `+`/`-` signs and no `@@` lines. Edit ▸ Select All (⌘A) still selects the whole diff.
- In History, select and copy the commit's author, short hash and subject over the Changes
  tab, the file path over the diff, and the title, author, hash and message on the Commit tab.

## 2026-12-08

### Added

- Settings ▸ Tabs ▸ "Open new tabs on History instead of Files" picks the screen a tab opens on
  until you switch it to another screen yourself. A tab you switched still opens on the screen it
  was last on.
- The sidebar shows the branch you have checked out in bold with a check mark, even while you
  browse another branch. A detached HEAD marks no branch.
- Right-click a local branch in the sidebar and pick Check Out to switch to it. rc-git refuses
  the switch, and changes nothing, when a file it would change has uncommitted work.
- Double-click a local branch in the sidebar to check it out. A single click still only shows
  the branch in History and Files; double-clicking a tag or a remote branch checks nothing out.
- Make the text larger or smaller: View ▸ Zoom In (⌘=), Zoom Out (⌘-) and Actual Size (⌘0),
  or the same keys with Control. Text grows in steps of 10% from 50% to 200%, and the rows,
  line numbers and columns that hold it grow with it; the toolbar and window tabs keep their
  size. Every window follows the same level, and rc-git remembers it after a relaunch.

### Fixed

- `rc-git dump <repo>` marks a file deleted from disk with `D` in the Files tree, as `rc-git
  status` does, instead of `-`, which read as a file with no change.

## 2026-12-07

### Added

- History can list every branch at once: View ▸ Show All Branches (⌥⌘A) or the All Branches
  button in the toolbar walks your local and remote branches and HEAD as one date-ordered list
  with the lane graph across them. Branches you hide in the sidebar, or leave out with show-only,
  stay out of the list. Each repository remembers the switch; turning it on from Files or Changes
  opens History, and clicking a branch in the sidebar selects its tip row.
- History rows show badges for HEAD and the branches and tags that point at them, before the
  subject.

- A tab opens on the screen it was last on (Files, History or Changes) instead of always
  Files: when rc-git relaunches or rebuilds and restores your tabs, and when you open the
  repository again with ⌘O, Open Recent or `open -a RCGit <folder>`. Each worktree
  remembers its own screen. A repository with no working tree opens on Files instead of Changes.

### Fixed

- File ▸ Open Repository… (⌘O) and the + button in the tab bar no longer do nothing when
  macOS refuses to show the Open panel, which can happen after rc-git is rebuilt or replaced
  while it runs. An alert now says the panel could not be shown and to quit rc-git and open it
  again.
- Show All Branches no longer fails the whole History list when one branch cannot be read (it
  points at a file or folder instead of a commit, HEAD points at a missing commit, or the commit
  is damaged). History lists every other branch, and a line above the list in warning color
  names the branches it left out and why. Branches the sidebar already marks as broken are named
  there too.
- With Show All Branches on, clicking a branch in the sidebar whose tip is further down History
  than you have scrolled now loads History down to it and selects its row, instead of doing
  nothing. A line above the list shows while it loads. It loads up to 2,000 commits per click;
  if the tip is further down, the line says so and another click loads more. A branch History
  does not reach gets a line saying so.
- Turning Show All Branches (⌥⌘A) on or off now applies at once to every open tab of the same
  repository, such as a tab for another of its worktrees, instead of only after that tab is
  opened again. Those tabs stay on the screen they are on, and keep their file history, search
  and open commit.

## 2026-12-06

### Added

- `scripts/dev.sh` builds the app and starts it; run it again after an edit and the open app
  picks up the new build by itself, so the second run only builds and says "already running".
- When you rebuild rc-git with `scripts/build-app.sh` while it is open, it relaunches into the
  new build with your tabs as soon as nothing is in progress (no sync, checkout or pull request
  merge running, no sheet or GitHub sign-in open, no commit message typed). Turn off
  Settings ▸ New Builds ▸ "Relaunch
  automatically when a new build is installed" to get a banner with an Update button instead.
- Set `RCGIT_DEBUG_LOG=1` to make rc-git write a log of what it does to
  `~/Library/Logs/rc-git/debug.log` (to the `--config-path` folder when the app runs with one),
  or give it an absolute folder instead. The file rolls over at 5 MiB, and Rebuild and Relaunch
  keeps the setting. Start the app with `open --env RCGIT_DEBUG_LOG=1 RCGit.app`.
- `rc-git dump <repo>` prints what a new tab on that repository shows, as text or with `--json`:
  in Files the banner and the top of the file tree, with `--view history` the ref list (folders
  collapsed and hidden as the sidebar shows them) and the first commits. Each list stops at
  `--rows` rows (40 by default) and says how many it left out. It reads the app's own tab model,
  so scripts and agents can check what the app shows without opening a window. Add
  `--config-path <folder>` to use that folder's settings instead of the app's.
- `rc-git render <repo> --out shot.png` draws the app's own window for a new tab on that
  repository off screen and saves it as a PNG, Files by default or `--view history`. Nothing the
  window would remember (tabs, recent repositories, window size) is saved, so your app is left as
  it was. It uses your settings, or the `--config-path <folder>` ones.
- A copy of rc-git built from a branch other than master shows the branch name beside the
  version in the title bar, in its own color, so you can tell copies built from different
  checkouts apart. Set `RCGIT_BUILD_LABEL` (and `RCGIT_BUILD_TINT=#rrggbb`) when running
  `scripts/build-app.sh`, or write them to `build/label`, to pick your own; a master build looks
  as before.
- The History sidebar lists branches, remotes and tags as folders: `feat/login` shows under a
  `feat` folder, and each remote's branches under the remote's name. Click a section or folder to
  collapse it. Hover a row and click the eye to hide that branch or folder (it stays listed,
  dimmed), or right-click for Hide, Show Only This and Show All Refs. Collapsed and hidden
  folders are remembered per repository, shared by its worktrees, and come back after a relaunch.
- Run rc-git with its own settings: `open -n RCGit.app --args --config-path <folder>` keeps tabs,
  recent repositories, window sizes, accepted host keys and GitHub accounts in that folder, so
  two copies of the app with different folders run side by side with their own settings.
  `rc-git --config-path <folder> auth …` and `pr …` use the same folder. The folder must already
  exist and be writable only by you. Rebuild and Relaunch keeps the folder.

### Fixed

- Opening a folder inside a repository (`open -a RCGit <folder>`, a folder dropped on the app,
  File ▸ Open) opens that repository instead of failing with "Could not open repository". A
  folder of a repository already open brings its tab forward. A submodule folder opens the
  submodule. The `rc-git` command line takes such a folder as its `<repo>` too. A folder under
  your home folder never opens a repository at the home folder itself.

## 2026-12-03

### Added

- The sidebar has a Background tasks section under Pull Requests. It lists what is running in
  the window: Fetch, Pull, Push, Sync and Back to Default, each commit, stash, discard and branch
  change, and Rebuild and Relaunch, which shows in every window. Each row says what the task is
  doing now and how long it has run. A fetch, a push or a rebuild has a stop button on its row.
  Ended tasks fold into "N finished", "N stopped" and "N failed"; click that line to see each
  one, how long it took, and why a failed one failed. The section hides while there is nothing
  to show.

### Changed

- Find in repository (⇧⌘F in Files) is several times faster: it reads many files at once, so a
  search over a large repository finishes in about a fifth of the time, and in about half the
  time while browsing the working tree.

## 2026-11-25

### Fixed

- The sidebar opens at its narrowest width in Files, History and Changes, and keeps that width
  when you widen the window: the extra room goes to the content beside it. A width you saved by
  dragging the sidebar's edge in an earlier build resets once; drag it again to set your own.

## 2026-11-19

### Added

- A pull request's tab can turn on GitHub's auto-merge when branch protection still blocks it:
  pick a method and click Enable Auto-Merge. The confirmation says in its own line that GitHub
  will then merge the pull request by itself once its requirements are met, including commits
  pushed to its head branch after you confirm, without asking you again; when the head branch
  lives in someone else's repository, it names that owner, who can push more commits. While
  auto-merge is on, the tab says so, with the method and who turned it on, and Disable Auto-Merge
  turns it off. The confirmation also says that a merge queue on the base branch, which RCGit
  does not check for, would use its own method instead of the one you picked. Turning auto-merge
  off goes through even when the title, the head commit or the base branch changed after you
  opened its confirmation. From Terminal: `rc-git pr auto-merge <n> --enable --method squash
  --head <oid> --base <branch> --yes`, or `rc-git pr auto-merge <n> --disable --yes`.
- Re-run Failed Jobs on a pull request's tab asks GitHub to re-run the failed jobs of the head's
  GitHub Actions runs (up to ten runs at a time). The confirmation lists each run with its failed
  checks and what it leaves out, and the note afterwards says how each run's request ended.
  From Terminal: `rc-git pr rerun <n> --head <oid> --base <branch> --yes`. rc-git never approves
  workflow runs from forks or first-time contributors.
- View Log on a finished GitHub Actions check of a pull request's tab shows that job's log in
  place of the description, as plain text: colours dropped, invisible and direction-changing
  characters shown as escapes, and nothing in it clickable. RCGit first checks with GitHub that
  the job ran on the head commit the tab shows, and shows nothing for a job it cannot match.
  Only the end of a long log is downloaded (about its last 2 MB), or, when GitHub's storage will
  not send just the end, its first 2 MB, and the tab says when part of it is left out. The log
  is titled with the job's own name as GitHub reports it, and the tab says so when that is not
  the check's name. Stop cancels a download; Close Log puts the description back. From
  Terminal: `rc-git pr logs <n> --check <name>` or `--job <id>`, which prints the job's name on
  stderr.
- Delete Branch on a merged pull request's tab deletes its head branch on GitHub. Before
  anything is sent, RCGit writes a backup ref in your repository that keeps the branch's commit
  (`refs/rc-git/backup/remote-branch/<name>`), and you type the branch's name to confirm. The
  delete tells GitHub the commit the branch must still be at, so if someone pushes to it after
  RCGit's last read, GitHub refuses and the branch stays; a GitHub Enterprise Server that cannot
  take such a delete refuses it, and the note says to delete the branch on its own page. The
  note afterwards names the backup ref and the `git push` that brings the branch back, which
  names your remote only when its name is a plain word and the repository's `https://` address
  otherwise. If you cancel, or the request cannot be sent, after the backup ref was written, the
  note names that ref and says the branch on GitHub was not touched. RCGit refuses
  a protected branch (`main`, `master`, `release/*`), the repository's default branch, a branch
  in someone else's fork, a branch someone pushed to after the merge, one another open pull
  request still uses, and a branch whose commit is not in your repository yet (click Fetch
  Changes first). A local branch of the same name is left alone; the note says so. From
  Terminal: `rc-git pr delete-branch <n> --head <oid> --base <branch> --confirm <branch name>`.

### Changed

- Re-run Failed Jobs now asks GitHub about each run first and re-runs only the runs that ran on
  the head commit you confirmed. A run that does not match is not re-run, and the note (and
  `rc-git pr rerun`, as `not-matched`) says which.

- The Merge confirmation lists what it is about to merge one fact per line, always in the same
  order: the repository and its host, the pull request's number, the GitHub account that
  merges, the base branch, the head commit and its branch, the method, the checks, and the
  title last. A title or branch name can no longer start a line of its own or look like one of
  those facts: line breaks, quote marks, invisible characters and unusual spaces in them show
  as escapes such as `\u{a0}`. When GitHub says your account could merge past branch protection,
  the confirmation also says that GitHub will not stop this merge if a requirement starts
  blocking before it runs, and a change to that since you opened the confirmation sends
  nothing.
- `rc-git pr merge` now needs `--base <branch>` beside `--head`, both as `rc-git pr view` prints
  them; a pull request moved to another base since you looked sends nothing. Without `--yes` it
  prints the confirmation one `would-merge` line per fact, and with it the same lines go to
  stderr before the request is sent. `merged` lines end with the base GitHub merged into.
- `rc-git pr merge --admin` prints the plan's fingerprint (`plan<TAB>…`, 32 hex digits) when
  run without `--confirm`, and the real run needs it: `--confirm <n> --plan <fingerprint>`. If anything in
  the plan changed since (a check, the title, what would be skipped), nothing is sent and it
  exits 11.
- A pull request's Changes view, and `rc-git pr diff`, compare its head with the commit GitHub
  reports its base branch at, not your local copy of that branch. When that commit is not in
  your repository yet, the view asks you to fetch instead of showing changes against another
  commit; `pr diff` prints `base<TAB>merge base<TAB>pull-request-base<TAB>commit`. Only a GitHub
  Enterprise Server that does not report the base commit is compared with your local copy,
  and the view and `pr diff` (`local-copy`) say so.
- `rc-git` quotes a path that holds a bidirectional, invisible or other hidden character, or a
  space other than the ordinary one, printing that character's bytes in octal, so a file name
  cannot hide its real name in a terminal. `rc-git pr view` prints a tab inside a description
  line as `\u{9}`. Titles, branch names and check names show unusual spaces and invisible
  characters as escapes too.

### Fixed

- Deleting a branch or a tag no longer writes a backup ref whose name differs from an earlier
  backup's only in upper and lower case (`…/Feature` beside `…/feature`). On the Mac's usual
  file system one would hide the other, so the earlier backup could read as the new one's
  commit; RCGit now refuses the delete, names both refs and changes nothing.
- A merge that GitHub says landed on another base branch than the one you confirmed (the pull
  request was moved to another base on GitHub after RCGit last read it) is no longer reported
  as merged into the base you confirmed: the tab shows a warning naming both branches, the log
  marks it, and `rc-git pr merge` prints `merged-into-other-base` and exits 13. When GitHub's
  answer does not name the base, the note no longer names one.
- A merge GitHub reported as done is no longer called refused when its answer also said the
  rate limit was spent; and an error RCGit cannot place no longer reads as "nothing was merged":
  RCGit reads the pull request again and tells you where it stands.
- After the window switched to another repository or GitHub account, a merge still running for
  the old one is logged under its own repository and never shows in the new one's tab of the
  same number, and a read still running for the old one's tab never lands in the new one's.
- A second Ctrl+C once `rc-git pr merge` has sent its request no longer ends the command as if
  it stopped between steps: it reads and prints the outcome first.

## 2026-11-18

### Added

- When branch protection blocks a pull request and GitHub says your account may merge past it,
  its tab shows a separate Merge Without Waiting for Requirements (Admin) control under the
  greyed-out Merge. It skips rules your team set for the base branch on purpose, so RCGit reads
  the pull request again first, lists what it knows will be skipped (required checks that failed
  or have not finished, a review that is still required or asked for changes, a branch that is
  out of date), says other rules GitHub does not report may be skipped too, and merges only
  once you type the pull request's number. If anything moved since you looked, including a
  check, nothing is sent. A pull request that can merge normally, or one GitHub does not let
  your account merge past protection, has no such control. Every attempt and outcome is written
  to the app's log. In Terminal, `rc-git pr merge <n> --method squash --head <oid> --admin
  --confirm <n>` does the same; without `--confirm` it prints what would be skipped and sends
  nothing, and `--yes` is not enough.

- A pull request's tab can merge it on GitHub: pick Squash and Merge, Create a Merge Commit or
  Rebase and Merge (only the ones the repository allows), then Merge. RCGit reads the pull
  request again first and asks you to confirm what it is about to merge: the repository and
  number, the title, both branches, the head commit, the method and how the checks stand. If
  anything moved since you looked, nothing is sent and the tab reads it again. Merge stays
  greyed out, with the reason, for a draft, a conflict, a closed pull request, branch
  protection that blocks it, or a signed-out account. Cancel works until the request is sent;
  after that the tab says it cannot be stopped. When GitHub's answer never arrives, RCGit
  never sends the merge again: it reads the pull request once more and tells you whether it
  merged, or that it cannot tell and you should look on GitHub. Your local repository is
  unchanged until you fetch. In Terminal, `rc-git pr merge <n> --method squash --head <oid>
  --yes` does the same, with `--head` set to the head `rc-git pr view` printed.

- A pull request's tab has a Changes view: the files the pull request changes since it left
  its base branch, as GitHub counts them, and the diff of the file you pick, read from your own
  repository. When its commits are not in your repository yet, Fetch Changes downloads them
  from the remote, with the credentials you saved for Fetch and never your GitHub token, into
  `refs/rc-git/pr/<number>/head`, a ref that never shows as a branch and is never checked out;
  Stop stays on screen while it runs. If the pull request moved after you opened it, nothing is
  downloaded and RCGit reads it again. When your copy of the base branch is missing, it says to
  fetch first rather than guess. In Terminal, `rc-git pr diff <n>` lists the same files (add
  `--fetch` to download them), and `rc-git merge-base` prints where two branches meet.

- The sidebar has a Pull Requests section for a repository on GitHub: the open pull requests
  of its remote, newest activity first, each with its number, title, author, branches and a
  check icon (passing, failing, running). Click one to open it in a tab on the page: its state,
  review, conflicts, every check with required ones first and a Details button naming the site
  it opens, and the description. Links in a description open in your browser only when you
  click them, and only web links; images show as their name. The list checks again every minute
  and an open pull request every 15 seconds while a check runs, only while the window is in
  front. When a check fails to load the section says "Couldn't check" and why rather than
  showing old results as current. With no account for github.com it offers to open Settings,
  and with several accounts on one host it asks which one this repository uses. A remote named
  through an alias in your ssh config (`git@github-work:…`) is found through the host the alias
  stands for. In Terminal, `rc-git pr list`, `pr view <n>` and `pr checks <n>` show the same.

- Settings has a GitHub Accounts list: Add Account… signs in to github.com or a GitHub
  Enterprise host through a GitHub App or an OAuth App (you get a code to enter on the host's
  own login/device page, and Cancel stays on screen while RCGit waits), or with a pasted
  personal access token. Before you sign in it says what each method may do, and after it shows
  the account, its scopes and when the token expires. Sign Out forgets the account and its
  token. Tokens stay in your login keychain and go only to the host you signed into. In
  Terminal, `rc-git auth login`, `status` and `logout` do the same with the same accounts.

- Files show an icon for their type, as VS Code draws them: TypeScript, Swift, Python,
  Markdown, JSON, Dockerfiles, Rust and a few hundred more, most in a color of their own, in the
  file tree, Go to File and Find in Files, drawn at the size VS Code draws them. A file deleted
  from disk keeps its icon dimmed, and a file of an unknown type keeps the plain file icon.

### Changed

- Window tabs are rounded pills with a repository icon: the current tab is filled, the others
  stay quiet until you point at them, and a tab's close button shows on hover. Tabs keep a
  fixed width from the left, with the + button right after the last one, and shrink only when
  the window runs out of room.
- The file, History and Changes panes sit on a rounded page inset from the window's edge, with
  the toolbar, tabs and sidebar on one shared background and no lines between them.
- The sidebar is open whenever a repository opens, even if you hid it earlier with View ▸
  Toggle Sidebar (⌃⌘S). A window too narrow for it opens the sidebar once it is wide enough.
- In the sidebar's ref list, a long branch or tag name ends in "…" instead of running under the
  scrollbar, and rows are taller and inset like the filter field above them, so the selected
  row no longer touches the sidebar's edges. Branches show a green icon, remote branches a blue
  one and tags a yellow one, here, in the branch picker (⌘B) and on the banner.
- In History, a commit you click opens across the whole window under the commit list, taking
  most of its height; drag the divider to resize it, or hide it with the close button on its
  right. Its Commit tab shows the message, author, hash and parents with the changed files on
  the right, and clicking a file opens it in the Changes tab: the files on the left, as a list
  or a tree, beside the diff. File Tree shows the commit's files in the Files pane. Files in
  both tabs show their type icon.

### Fixed

- When a GitHub sign-in stops partway (the host declines or expires the code, or the token
  check fails), you can start again from the same sign-in sheet; it no longer says another
  sign-in is still waiting for its code.
- Signing in to GitHub always puts the token in a new keychain item of RCGit's own, so an item
  another program left under RCGit's name never receives it.

## 2026-11-17

### Added

- Help ▸ Changelog opens this list of changes. It shows the changelog of the build you are
  running, so a rebuild brings its new entries with it.

### Changed

- New colors in light and dark: quiet near-neutral surfaces, faint dividers, and an indigo
  accent on focus rings, links and the main button. Lists drop the alternating row shading,
  and hovered and selected rows take a soft neutral fill.
- Rows are taller and icons a little larger, captions are easier to read, and the quick panels
  and the branch picker have rounder corners.
- The toolbar shares the sidebar's color, and Files, History and Changes sit in one switch with
  the current mode filled in. The branch name at the top of the sidebar no longer sits in a
  gray box; it highlights when you point at it.
- History commit titles are larger, with the hash, author and date in a quieter tone, and a
  commit row highlights under the pointer. Sidebar section headings, folder and branch icons
  take quieter tones too. In Changes the tick boxes are gray instead of blue, and each file's
  status letter is a small colored mark.
- Go to File, Find in Repository, Open Recent and the branch picker (⌘B) share one look: a
  large borderless search field over a thin divider, and roomier result rows.
- Added and removed lines in a diff carry a stronger tint along the line numbers, so changes
  stand out at the edge. Source code uses new syntax colors: strings green, functions blue,
  types cyan, comments in a quiet gray.
- The markdown preview has more room around headings and blocks, and its headings are no
  longer bold. Commit titles, window titles and empty-pane messages take a lighter weight or a
  quieter tone, and Blame drops its striped rows.

## 2026-11-12

### Added

- View ▸ Wrap Lines wraps long lines in every diff and in the file viewer. Turn it off and
  long lines scroll sideways instead, with a scrollbar on each axis. The top line stays in view
  when you switch, and the choice is remembered. The path bar has the same toggle.
- View ▸ Expand Diff shows the History or Changes diff across the whole window. Use it again,
  or the path bar toggle, to bring the panes back.
- The History commit list has a header with author and date columns you can drag wider or
  narrower. The date column opens fitted to the widest date, and a width you drag is kept.
- Every long list draws a scrollbar, and the scrollbars stay visible.
- Each repository window shows its tabs in a strip under the toolbar: equal-width tabs, a close
  button on each, and a + that opens another repository.
- The diverged sheet has Open in Terminal. It copies the rebase command and opens Terminal in
  the checkout.
- A stash row shows its commit id when you hover over it.

### Changed

- rc-git is rebuilt on a new drawing engine. Files, History, Changes, blame, the markdown
  preview, Go to File, Find in Repository, Open Recent, Settings, sync, About and Rebuild and
  Relaunch all came across, and tabs, recents and the window frame carry over from the old
  app.

### Fixed

- A repository opened from a window joins that window as a tab instead of opening a window of
  its own.
- A window you close no longer comes back as a tab at the next launch.
- Shortcuts for commands that act on every window, such as Show Hidden Files, take effect.
- Dragging a History column wide stops at the right place when the graph column is hidden.

## 2026-11-03

### Added

- Control-R opens the recent repository picker.
- The Find in Repository panel has a close button.

## 2026-10-29

### Added

- ⇧⌘F on the Files tab finds text in every file of the repository.

## 2026-10-25

### Added

- ⌘R opens a picker of recent repositories. Type to filter it.

## 2026-10-15

### Added

- Settings lists the ssh hosts you approved, with Remove.
- A banner names the saved tabs that did not reopen at launch.
- A large markdown file shows a placeholder while its preview builds.
- History shows the committer time while you filter by date.

### Fixed

- A markdown preview no longer flashes the previous file's content when you switch files
  quickly, and emphasis, links and block quotes render the way CommonMark does.
- A linked worktree's Changes refresh when its exclude file changes, and a repository opened
  through its `.git` folder is named after its working folder.
- rc-git refuses to delete a tag that moved since you looked at it, and refuses stash actions
  when the stash list and its log disagree.
- Push, pull and sync report a rejected push, a credential redirect to another host and a
  local upstream branch correctly.
- Blame marks lines at a shallow clone's boundary, and diffs show a path that changes between
  a file and a submodule.

## 2026-10-14

### Fixed

- Go to File shortens long rows in the middle, shows listing failures in the panel, and no
  longer reopens the open file on a double-click.
- An empty tree says why it is empty instead of asking you to open a repository.
- Sheets with a text field put the cursor in it.
- Branch, tag, stash, discard and switch actions check every path before they write, refuse a
  name that already exists, and say how far a failed step got.

## 2026-10-13

### Fixed

- History: the ref filter takes arrows and Return, unreadable refs are listed instead of
  dropped, date filters cover whole local days, search stays within the file you are looking
  at, and graph lanes stay visible on the selected row.
- Changes: the list stays on screen while it rescans, long rows keep their status letter, a
  click on any row of a hunk discards that hunk, and the commit box no longer turns quotes and
  dashes into typographic ones.
- The Edit menu has Undo, Redo, Cut and Paste.
- History of This File no longer shares a shortcut with Hide Others.
- Tabs on a disk that is not mounted at launch stay in the tab list, and the same repository
  never opens in two tabs.
- Closing a tab cancels its running sync.
- Sheet buttons stay disabled until their fields are filled.
- Markdown previews follow CommonMark more closely: lists, quotes, fenced code, HTML blocks,
  bare URLs and heading anchors. A link to another app asks before it opens.
- Syntax colors for Swift comments and keywords, booleans, and markdown table cells.
- ssh remotes read your ssh config the way OpenSSH does (HostName, Include, IdentityAgent,
  HostKeyAlias, quoted values) and check every known_hosts file. A changed key for a host you
  approved is refused.
- Rebuild and Relaunch can be cancelled, reports a build killed by a signal, and keeps your
  tabs when the relaunch fails.
- Credentials are stored in rc-git's own keychain items and read once per sync.

## 2026-10-12

### Fixed

- Push goes to the push URL and remote git would use, keeps hook output, and counts a push as
  done even when the tracking ref could not be updated.
- Sync can publish a branch the remote does not have yet, and fetch works on a detached HEAD.
- Cancel ends a stuck HTTPS or ssh fetch or push.
- An ssh connection that times out names the step that timed out.

## 2026-10-08

### Fixed

- Blame follows renames, and stops at a size limit instead of reading a huge file.
- Diff line numbers for an empty side match git's.
- rc-git refuses to delete a branch that moved, or one checked out in another worktree.
- Stash apply and pop act on the entry you picked, not on whatever sits at its position.
- Commit, discard and switch refuse paths inside a submodule, special files, and changes made
  during a merge.

## 2026-10-07

### Fixed

- The working tree status matches git's: the exec bit, files inside nested repositories,
  checked-out submodules, a folder that replaced a file, and names that differ only in case or
  Unicode form.
- Untracked files show on a branch with no commits yet, and your global ignore file applies.
- File history and blame work in shallow clones, and a wrapped commit title reads as one line.
- Annotated tags show their commit in History and blame.
- rc-git refuses paths through a symbolic link, `.git` paths, and names that differ from an
  existing one only in case.
- Repositories under `/tmp` or reached through a symbolic link refresh when their files change.

## 2026-10-06

### Added

- ⌥⌘R rebuilds and relaunches without opening the update window first.
- ⇧⌘T reopens the last tab you closed.

### Changed

- In History, the commit list sits over the open commit's details and the picked file's diff
  fills the right pane. Changed files show as a folder tree by default, with a switch to a
  flat list.

### Fixed

- A tab you close with ⌘W does not come back at the next launch.

## 2026-09-30

### Added

- Back and forward step through the files, commits and tabs you visited.
- TypeScript files are highlighted, and you can follow an import to the file it names.

### Fixed

- The file pane empties when you step back to a file that no longer exists.

## 2026-09-29

### Added

- The ref list opens from a popover, and the sidebar has one native look.
- When a sync finds the branch has diverged, rc-git hands over the `git pull --rebase` command
  to run yourself.

### Fixed

- Ahead and behind counts compare against origin when a branch has no upstream.

## 2026-09-28

### Added

- Files and Changes show a banner naming the branch, commit or ref you browse. Click it, or
  press ⌘B, to pick another.
- View ▸ Show Hidden Files (⇧⌘.) shows the clutter rc-git hides by default, such as
  `.DS_Store`. Repositories with a checkout open on the working tree.

### Fixed

- Code blocks in the markdown preview no longer collapse to one character a line.

## 2026-09-27

### Added

- The markdown preview shows tables, task lists, footnotes and images, and its links work: a
  link to a file in the repository opens that file.
- Repository ▸ Back to Default switches back to the default branch.

## 2026-09-26

### Fixed

- The change list no longer rescans once for every file event.

## 2026-09-25

### Added

- Closed tabs stay in the list a launch can restore.

### Fixed

- A stuck sync can be cancelled, and it times out on its own.
- The history drawer keeps its layout when you drag its divider.

## 2026-09-21

### Changed

- Discarding working changes no longer asks you to type a phrase.

### Fixed

- The rebuild check no longer spins forever.
- The history drawer's diff pane no longer shrinks to nothing.

## 2026-09-20

### Added

- The change list groups files by folder.
- Each mode's navigation sits in one left panel, and the tree pane fits its rows.
- The window title shows the build's version.
- The app rebuilds and relaunches itself from its own menu.

### Fixed

- Tabs are saved before a rebuild relaunches the app.

## 2026-09-19

### Added

- The file viewer is faster and highlights only what is on screen, and markdown files have a
  preview.
- The Changes tab has Fetch, Pull and Push buttons.

### Fixed

- ssh config Host patterns match regardless of case.

## 2026-09-18

### Added

- ssh remotes: rc-git asks before trusting a new host key, asks for a key's passphrase, and
  keeps credentials per kind.

### Fixed

- ssh config HostName, User and Port apply to alias remotes.

## 2026-09-17

### Added

- Fetch, pull, push and sync over ssh and HTTPS, from the Repository menu and the toolbar's
  Sync button. rc-git asks for credentials when a remote needs them.

## 2026-09-11

### Added

- History shows the commit's details in a drawer on the right, and the commit list takes the
  full height.

## 2026-09-10

### Added

- Each repository opens in a native window tab, and the tabs come back after a relaunch.

## 2026-09-08

### Added

- The Changes tab: see what changed in the working tree, commit it, stash it or discard it.

## 2026-09-07

### Added

- rc-git: browse a repository's branches, tags, files and history, read files, and diff and
  blame them.
- History has a lane graph, a commit search by message, author and date, history of a single
  file, and commit details with body, committer, refs and parent links.

### Fixed

- The History commit list no longer collapses to zero height.
