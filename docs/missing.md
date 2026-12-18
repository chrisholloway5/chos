# What is still missing

On 18 December 2026 we compared everything we could think of in Windows and Linux with what the code of chos really does. Each gap was checked a second time in the code.

- **192 things can be built now.** They are below, in 21 parts. What people use most comes first.
- **40 groups of things [have to wait](#what-has-to-wait)** for hardware, for the network, or for programs from other makers.

A box is ticked only when the thing works and has passed its tests. What is already there is in [programs](programs.md), and the long view is in the [feature list](features.md).

Until Phase 5, chos is a window on another system, such as Windows. Below, **the PC outside** means that system.

## What can be built now

### 1. Power, lock and shutting down

Today there is only Shut down, and it erases everything at once.

- [ ] **Restart and Lock beside Shut down.** The power button opens Lock, Restart and Shut down. One honest question says what will be lost. The same on a right-click on Start and with Alt+F4 on the empty desktop.
- [ ] **Lock the screen with a PIN or password.** By hand, after a time, or with a key. Windows keeps Win+L for itself, so there is a second one. Lock hides all windows and shows the time and how many messages wait. The PIN is kept only in scrambled form, and each wrong try makes you wait longer. You can still shut down if you forget it. It says plainly that it guards only this running session.
- [ ] **Dark screen after a time, screen saver, Keep awake.** After a chosen time the screen turns black or shows a quiet clock or your pictures. Drawing stops to save power, and it locks if you want. Keep awake prevents that. The monitor itself stays on until Phase 6.
- [ ] **Closing the window around chos asks first.** It counts as pressing the power button. Settings says what that does: ask, shut down, restart, lock or go dark. The real button uses the same setting from Phase 5.
- [ ] **Same windows and unsaved text after a restart.** The same programs open again in the same places, with their files, folders and unsaved text. It can be switched off. With part 3 it also works after shutting down.
- [ ] **A Power page in Settings.** Times for dark screen and lock, Keep awake, what the power button does, windows after a restart, watts now and energy since the start. It also says what does not work yet, such as sleep.
- [ ] **One list of what holds up a shutdown.** One question lists everything that is unsaved or still working: Save all, Shut down anyway, Cancel.
- [ ] **Shut down at a set time, and cancel it.** In so many minutes or at a time of day, by command (with /a and -c to cancel) and in the power menu. A message counts down and has a Cancel button.

### 2. Search that finds everything

Today the search compares what you type, as one piece, with the names of programs. It shows at most six files.

- [ ] **Find a tool by the name you know.** Each word counts on its own, and every program knows its names from Windows and Linux, in Start and in Run. For a tool that chos does not have yet, it says so.
- [ ] **Forgive mistakes, most used first.** One wrong or missing letter is fine, first letters work (tm for Task Manager), what you open most comes first, and the last line shows all files in Files.
- [ ] **Recent files, most used and new programs.** In Start, in Files and in the Open window. Privacy clears them and can switch them off.
- [ ] **Find single settings, and a search box in Settings.** Every setting is a result. It opens the right page with the row marked, and simple switches change right in the list. The same box stands in Settings.
- [ ] **Do things from the search.** Type shut down, lock, dark theme, empty the bin or show the desktop, press Enter, done. What cannot be undone still asks.
- [ ] **Answers at once: sums, units, dates, times.** 12*1.21, 15% of 80, 10 km in miles, 3 weeks from today, time in Tokyo: the answer is the first result, and Enter copies it.
- [ ] **A real text box, and a menu on results.** The same text box as everywhere else. Files get Open, Show in folder and Copy as path.
- [ ] **More ways into the search.** Win+S and Win+Q, typing on the empty desktop, and a search button on the taskbar that can be hidden.
- [ ] **Find open windows, stop programs, start services.** Windows are found by their title. Typing stop or start and a name offers that program or service. Ending one asks first.

### 3. Files that are still there tomorrow

Today all files are gone after shutting down. Until Phase 6, an ordinary file on the PC outside can stand in for the drive, just as a window stands in for the screen.

- [ ] **Files, settings and accounts stay after shutting down.** The program that shows the window keeps it all in one ordinary file and puts it back at the next start. It writes a new file beside the old one and then swaps them, so a crash harms nothing. A newer chos can still read it, and a damaged file never stops the start. It is not encrypted, and says so. The real drive follows in Phase 6.
- [ ] **Bring files in and out.** One folder you choose on the PC outside shows up as a drive in Files. It is off at first, and nothing outside that folder can be reached. It stands in for a USB stick.
- [ ] **Copy and paste between chos and the PC outside.** Text copied on one side can be pasted on the other. A switch in Privacy turns it off.
- [ ] **Room for more files and longer names.** Join chos's own file system to the desktop. It is tested on plain files and has room for far more, but no program uses it yet. Folders, lists and search must stay quick with thousands of files, and a ZIP with 1,000 files must unpack.
- [ ] **Shortcuts and links.** Create shortcut to a program, file or folder, with a small arrow on the icon. It says so if the target is gone. Also ln -s and mklink. Links that go round in a circle do no harm.
- [ ] **When a file was made, changed and last opened.** Three dates, used by Properties, sorting, cleaning up and the stat command.
- [ ] **Your own name and picture, a name for this PC.** Full name, picture, renaming, switching an account off. The name of the PC shows in About and in hostname.
- [ ] **A short welcome at the first start.** Name, light or dark, size, time zone and form of dates, then a look round in five steps. Everything can be skipped. It only makes sense once settings stay.

### 4. Files as people know it

Files is used most, and lacks what everybody expects.

- [ ] **A search box in Files.** Ctrl+F or F3. It finds while you type, in this folder and below, and shows the folder of each result. Open, copy, delete and Show in folder work there. The same matching as in the start search.
- [ ] **Drag files, and select with a frame.** Drag to folders, other windows, the side, the bin, the Terminal and programs. A label says copy or move, Ctrl and Shift change it, Esc stops. Select with a frame, or with Ctrl, arrows and Space.
- [ ] **Sort by clicking a heading.** By name, date, kind or size. A second click turns it round. file2 comes before file10. Each folder remembers it.
- [ ] **Own folders at the side, a path to click on.** Pin and order your folders, and see recent ones. Each part of the path opens, small arrows list the folders in it, and typing completes.
- [ ] **Typing a name, and the usual keys.** Letters typed quickly count as one word, and all usual keys work.
- [ ] **Sizes, kinds and dates people can read.** The total size of a selection, MB and GB, how many things are in a folder, an icon and a plain name for each kind, dates as chosen in Settings, with Today and Yesterday.
- [ ] **Undo in Files.** Ctrl+Z takes back moving, copying, renaming, making and deleting, at least ten steps. Ctrl+Y does it again.
- [ ] **Open with, and default programs.** A list of fitting programs with a tick for always, and a page in Settings.
- [ ] **Properties of a file or folder.** Alt+Enter shows kind, place, size, dates, owner and rights, also for several files together.
- [ ] **A question when a name is taken.** Replace, skip or keep both, the same answer for all if you want, and folders can be joined.

### 5. Windows, taskbar and keys

Used every minute. Some keys and mouse buttons don't reach chos at all today.

- [ ] **Small live pictures above the taskbar.** A live picture, title and cross for each window when you point at its button.
- [ ] **Snapping that fills the screen.** The free half offers your other windows, the shared border resizes both, and the pair stays together.
- [ ] **More ways to divide the screen (Win+Z).** Thirds, two thirds, top and bottom halves, shown as small layouts on the maximise button.
- [ ] **Windows open as you left them.** Same size and place, maximised or not, if it still fits the screen.
- [ ] **All mouse buttons, and scrolling sideways.** A wheel click opens another window, the side buttons go back and forward, Shift+wheel scrolls sideways. For Linux users a wheel click can paste marked text.
- [ ] **Keys that never arrive, and a stand-in Windows key.** Every key the PC outside lets through arrives in chos. A key you choose, such as the right Ctrl, stands in for the Windows key, which Windows keeps for itself.
- [ ] **Short movements.** Opening, closing and snapping move for less than a fifth of a second and never make a click wait. Off when Less movement is on.
- [ ] **More in the menu of a taskbar button.** Last files, windows by title, tasks such as New note, and End task. The same in Start.
- [ ] **Alt+Tab with arrows, Del and a cross.** Also Ctrl+Alt+Tab, which stays open, and a key for the windows of one program.
- [ ] **chos over the whole monitor.** A key makes chos cover the whole monitor, and back, so that it feels like the real thing.
- [ ] **Full screen for one program (F11).** F11 lets a window cover everything, F11 or Esc brings it back.
- [ ] **Menu on the Start button (Win+X) and on the clock.** Task Manager, Terminal, Run, System Log, Services, Storage, Settings and power. The clock offers its date and message settings.

### 6. The corner by the clock

What people press many times a day, one click away.

- [ ] **Quick settings (Win+A).** One panel: theme, do not disturb, night light, size, contrast, Magnifier, On-Screen Keyboard, screenshot, lock. Volume and network join it in Phase 6.
- [ ] **A month behind the clock.** A month to turn, today marked, dots and a list for events, week numbers. A click opens Calendar.
- [ ] **Messages that wait for you.** Up to three together, a cross on each. They stay while you point at them, and the list is grouped by program.
- [ ] **Buttons in messages, such as Snooze.** Up to three buttons (Snooze for 5, 10 or 15 minutes, Stop, Show in folder), also by keyboard.
- [ ] **Clipboard history (Win+V).** The last 25 texts, files and pictures. Pin, delete or clear them. Can be switched off in Privacy.
- [ ] **Night light, dark theme by time, darker picture.** Warmer colours with a strength, by hand or at set times, and the theme too. A slider darkens the picture, because the monitor's own brightness waits for Phase 6. Screenshots keep their true colours.
- [ ] **Signs for what runs in the background.** Timer, packing, do not disturb, Magnifier, a failed service. A click opens it, an arrow shows the rest.
- [ ] **Do not disturb that lets alarms through.** Alarms always show. A switch for each program, set times, for one hour, in full screen, a sign that it is on, and a list of what you missed.
- [ ] **Seconds, weekday and other cities at the clock.** Switches for seconds and weekday, and chosen cities in the panel.

### 7. Writing

The Text Editor has no find and no line wrap. Small text boxes are in every program.

- [ ] **Find, replace, go to a line.** Ctrl+F, Ctrl+H, Ctrl+G and F3, with all hits marked and counted.
- [ ] **Wrap long lines.** A switch that breaks lines at the edge of the window.
- [ ] **Larger and smaller text in the editor.** Ctrl with plus, minus, 0 or the wheel, remembered.
- [ ] **Tabs in the Text Editor.** Several files in one window. Ctrl+Shift+T opens a closed one again.
- [ ] **Undo and a menu in every small text box.** Undo, a right-click menu, and a double click that marks a word, in names, search boxes and forms.
- [ ] **Spelling check.** It underlines mistakes, suggests words and learns yours. First a free English word list. Also in Sticky Notes and Calendar.
- [ ] **Copy the text of a message or question.** Ctrl+C or a right-click copies it, to ask somebody or to search for it.
- [ ] **Line numbers, indents, brackets, moving lines.** Line numbers, a new line starts like the last, matching brackets are marked, Alt with arrows moves lines.
- [ ] **Word count, date and time, line ends.** Words and letters in the bottom line, F5 puts in date and time, line ends for Windows or Linux.
- [ ] **Files over 256 KB.** Open up to several MB and stay quick.

### 8. Letters, signs and sums

Most people in Europe can't write their own language in chos yet.

- [ ] **Letters with accents.** First about 120 more, for western Europe. They fit into the way text is drawn today. A letter that is still unknown shows as a box.
- [ ] **Typing accents and signs.** Hold a letter to choose, a compose key, Alt and a number as in Windows, and the Character Map types into the last window.
- [ ] **Calculator: percent, root, square, memory.** The usual keys: %, root, square, 1/x, CE and memory.
- [ ] **History of sums.** A list beside the keys. Click on a line to use it again.
- [ ] **Greek, Cyrillic and other letters.** The part that draws text needs room for more than 256 letters first. Then the letters themselves.
- [ ] **Emoji and signs while typing (Win+.).** A panel with search and the last used ones, for every text box.
- [ ] **Scientific calculator with brackets.** Brackets, times before plus, powers, logarithms and angles.
- [ ] **Units, and days between dates.** Length, weight, temperature, data and time. Days between two dates, or a date plus some days.
- [ ] **Calculator for programmers, and graphs.** Numbers in base 16 and 2, and a curve drawn from a formula.

### 9. The Terminal for every day

What a Linux user misses in the first ten minutes.

- [ ] **Start programs by typing their name.** Type notepad, calc or settings, with a file after it if you like.
- [ ] **Tabs and split panes.** Tabs, and a split to the right or below, by key and by click.
- [ ] **Find in the output, and scroll back further.** Ctrl+Shift+F, and 10,000 lines.
- [ ] **Search and keep earlier commands.** Ctrl+R, F7, F8 and !!, and one list for all windows that stays.
- [ ] **Suggestions while typing.** The rest of a command in grey, and Tab also for options, services, accounts, variables and programs.
- [ ] **less and more.** Read page by page, search in it, leave with q. Also dir /p.
- [ ] **Mark text, window title, text size, more keys.** Double and triple click, mark all, a title with the folder or command, Ctrl with plus, Ctrl+Alt+T for a new one. Ctrl+Shift+C never stops a command.
- [ ] **Own short names for commands.** alias, unalias and doskey, with ll ready-made.
- [ ] **Small helpers for pipes.** cut, tr, uniq, tee and xargs, and 2> to send errors to a file.
- [ ] **tree, which, du, diff, tail -f, top.** These, and where, pkill, clip, uptime, hostname and systeminfo.
- [ ] **The rest of grep, find, ls, cp, sort, and sed.** Lines around a hit, whole words, find by size and age, sort by a column, replace text.
- [ ] **Did you mean, colours, pasting several lines.** A guess at what you meant, colours for hits and kinds of files, a question before pasting several lines, lines that fit again.

### 10. The desktop surface

Many people keep their files on the desktop. Comes after parts 3, 4 and 5.

- [ ] **Your files and folders on the desktop.** Everything in the Desktop folder stands on the screen with its name.
- [ ] **A useful right-click menu on the desktop.** New, Paste, View, Sort, Refresh, screen settings, Open in Terminal, with menus of a second level.
- [ ] **Select, rename, delete and copy icons.** As in Files: frame, Ctrl, F2, Del, Ctrl+C and Ctrl+V, dragging.
- [ ] **Arrange, sort, size, lock or hide icons.** Put them where you like or in a grid, sorted, in three sizes, locked or hidden.
- [ ] **Put a program, file or folder on the desktop.** One entry in the right-click menu makes a shortcut. It needs the links of part 3.
- [ ] **More for the wallpaper.** Choose it in Settings, fit or fill, one plain colour, a slideshow, one for light and one for dark.

### 11. Looking at and opening files

Windows for opening and saving are in every program, and all pictures look the same in Files. Comes after part 4.

- [ ] **Full Open and Save windows.** Places at the side, dates, sizes, sorting, New folder and a choice of kinds.
- [ ] **Tabs, and two folders side by side.** Ctrl+T, Ctrl+W and Ctrl+Tab, and a button that splits the window.
- [ ] **Large icons and other views.** Large icons, tiles and a short list, changed with Ctrl and the wheel, remembered for each folder.
- [ ] **Small pictures of photos.** Small pictures in Files and Open windows, made bit by bit in the background and kept.
- [ ] **Look into a file with Space.** Space shows a text or picture without opening it. A pane at the right can do the same.
- [ ] **Folder tree at the side.** Small arrows open the folders below.
- [ ] **Open several, in a new window, Show in folder.** Everything selected opens, a new window is in the menu, and the file is marked.
- [ ] **Options for Files.** First folder, opening with one click, and Ctrl+H to hide names with a dot.

### 12. Task Manager and Performance

When something is slow, the first question is which program it is. chos can't say that yet.

- [ ] **Which program makes the PC busy.** Measure each window and each background job with the card's own clock, and show it in Task Manager.
- [ ] **Task Manager lists everything that runs.** Also services, tasks and commands, with a search box.
- [ ] **Links to other tools, and Run new task.** Buttons for Performance, Start-up Programs and Services, and a box to start something.
- [ ] **Sort and widen columns in every list.** The same headings in Services, System Log, Scheduled Tasks, Start-up Programs and Users.
- [ ] **Each processor core, speeds, fan.** A small graph for each core, and the speeds and fan of the card.
- [ ] **Details of a program.** Which files it has open, how long it has run, and a live list of what changes files.
- [ ] **A small meter that stays in view, and warnings.** A small strip with three values, and a message when one stays too high.
- [ ] **Record performance, more in System Information.** Save a recording as a file. More facts about the PC, with search.

### 13. Several desktops and more for windows

Linux users expect several desktops, and Windows users their own taskbar. Comes after part 5.

- [ ] **Several desktops, and a view of all windows (Win+Tab).** Make, name and switch desktops by key and click, and drag windows from one to another.
- [ ] **Own order on the taskbar and in Start.** Drag to move, and groups of tiles in Start.
- [ ] **Settings for the taskbar.** Side of the screen, small, hidden until needed, programs at the left, with names.
- [ ] **Files and folders in Start.** Pin files, folders and settings, hide sections, choose the size.
- [ ] **Numbers and progress on taskbar buttons.** A number for what waits, the progress of packing, a call for attention, a double mark for several windows.
- [ ] **Put all or all other windows away.** Win+M, Win+Home, shaking a window, and a quick look at the desktop.
- [ ] **Move and size by keyboard or from anywhere.** Move and Size in the window menu with arrow keys, and Alt with dragging anywhere in the window.
- [ ] **The other known shortcuts.** Win+Shift+number, Win+U, Win+Pause, Alt+Esc, Ctrl+click, and letters, Home and End in menus and lists.
- [ ] **A short label for buttons, cut-off names and files.** A label after half a second for title bar buttons and long names, and size and date for files.
- [ ] **Sets of windows.** Save several programs in their places under a name, and open them with one click.
- [ ] **More than twelve windows, active corners, focus by pointing.** More windows, an action for each corner, and as a choice a window gets the keys when you point at it.

### 14. Easier to see, point and type

Some people can't use chos without these.

- [ ] **Larger text alone, and sizes above 150 %.** Up to 300 %, and larger text without the rest.
- [ ] **Find the pointer.** Ctrl shows a ring. Other colours, a cross over the whole screen, hidden while typing.
- [ ] **Sticky and slow keys, repeat speed, Caps Lock sign.** Today these work only on the On-Screen Keyboard. They are meant for the real one too. The sign needs the keys from part 5.
- [ ] **Mouse by number pad, click by waiting.** The number pad moves the pointer, a long press holds the button, and resting the pointer clicks.
- [ ] **Colour filters, a tint, own contrast colours.** Grey, inverted, filters for colour-blindness, a tint over the screen, contrast colours to change.
- [ ] **Magnifier for the whole screen.** The whole screen or a strip, inverted if you want, with Ctrl+Alt and the wheel.
- [ ] **On-Screen Keyboard: number pad, opens by itself.** A number pad. It opens at a text box and can press when you rest on a key.
- [ ] **Typing mark, and a flash for alarms.** Width and colour of the mark, and a screen that flashes for alarms, because there is no sound.
- [ ] **All shortcuts in one list, change and add.** A page with all of them, to change or add your own. Letters on buttons with Alt.

### 15. Many files at once, ZIP and deeper search

For people with many files. Comes after parts 2, 3 and 4.

- [ ] **Find words inside files.** A switch in the search of Files. It shows the line that fits and works in small steps in the background.
- [ ] **A ZIP file like a folder.** Walk through it, open a file inside, add and remove files.
- [ ] **Filters and saved searches.** Kind, date and size, folders to leave out, and a search kept at the side.
- [ ] **Rename many files at once.** Numbers, replacing words, and a look at the result before it happens.
- [ ] **Copy to, Move to, templates.** A choice of the last folders, a new folder with the selection, templates, a copied text or picture as a new file.
- [ ] **Choose, widen and group columns.** Drag the borders, choose columns, group by date or kind.
- [ ] **More in the Recycle Bin.** Sort, search, put back somewhere else, and the number of days in Settings.
- [ ] **Turn, shrink or change many pictures.** From the right-click menu, as copies.
- [ ] **ZIP with a password, where to unpack, tar.gz.** Choose the folder and the kind, open and make locked ZIP files.
- [ ] **Compare, find duplicates, check sums, look at bytes.** Two files side by side, the same file twice, a check sum to compare, any file byte by byte.
- [ ] **Stars, tags, colours, a Terminal in Files.** Mark files and list them at the side. A key opens a Terminal below the list.
- [ ] **7z, xz, zst and RAR.** Open them. Useful once files can come in, with part 3.

### 16. Upkeep and administrators

Safer changes, and a way back.

- [ ] **A question before big changes, sudo and runas.** A Yes or No that no program can answer by itself, also for folders closed to you. Every answer goes into the log.
- [ ] **Earlier versions of files, and restore points.** After part 3. chos's own file system can keep how everything was on each day. Look at an older state of a file, or go back as a whole. This is no backup, because it lies on the same drive.
- [ ] **All options of a scheduled task.** Missed runs, a time limit, several times, copying a task, the next runs.
- [ ] **Tasks when something happens, and every run.** Also when nobody is there, when a program opens or a folder changes, and a list of all runs.
- [ ] **Everything that starts by itself in one list.** One list with a switch for each, also for files and commands.
- [ ] **Clean-up with ticks, storage by kind.** Tick what may go, choose after how many days, see space by kind and as a map.
- [ ] **Save, load and compare settings, a command for them.** Save and load, show only what I changed, and change settings in the Terminal.
- [ ] **Clear traces, security overview.** One button for all traces, and one page with firewall, accounts and the last changes.
- [ ] **Variables that stay, hide programs.** A page for variables, and programs you do not want leave Start.
- [ ] **Clean start, start as new but keep files.** Start once without added services and programs, start again as new with your files kept, and show how long starting took.
- [ ] **Firewall rules: names, switches, saving.** A name, off for a while, back to normal, save as a file.

### 17. Scripts and the rest of the Terminal

Linux users and administrators write small scripts. Comes after part 9.

- [ ] **Script files.** .sh and .bat files with arguments, also as scheduled tasks.
- [ ] **if, for, while.** Conditions and loops, the Windows way and the Linux way.
- [ ] **$( ), & and jobs.** Use the output of one command in another, and run one in the background, also after the window closes.
- [ ] **Commands that ask: read, pause, nano.** These, and choice.
- [ ] **Start-up file, functions, more variables.** A file that runs at the start, functions, %DATE% and $RANDOM, [abc] and {a,b}, commands over several lines.
- [ ] **Everyday names of PowerShell.** Get-ChildItem, Get-Content, Select-String and about 30 more.
- [ ] **awk, seq, printf, bc, sleep, watch, time, cal.** Their usual forms, with examples in the help.
- [ ] **stat, gzip, sha256sum, icacls, crontab, rsync.** These, and attrib, base64, at, robocopy, logger and basename. rsync and robocopy only between folders of chos.
- [ ] **Looks of the Terminal, and waiting.** Colours, prompt and profiles, sliding down with one key, a question before closing, a message when a long command is done, paths to click on.

### 18. Calendar, to-do and notes

For planning the day.

- [ ] **To-do list.** Tasks with a date, a star and steps, a list for today, reminders.
- [ ] **Notebook for longer notes.** Pages in sections, search over all of them, headings and lists.
- [ ] **First day of the week, week numbers, country formats.** Choose the country or each thing alone, used in every program.
- [ ] **More for events.** Notes, several reminders, dragging to move or lengthen, changing one day of a series.
- [ ] **Several calendars, search, list, year.** Show and hide calendars, find an event, a list and a year view.
- [ ] **Several timers, focus time, breaks.** Timers with names, work and break in turn, a hint after long use, time spent in each program.
- [ ] **Sticky Notes: search, bold, boxes to tick.** Search in all notes, bold, lists, boxes to tick.
- [ ] **Holidays, birthdays, contacts.** A list of people with birthdays, and public holidays of some countries built in.
- [ ] **Compare times of cities, small live panels.** A slider over the day, sunrise and sunset, panels for clock, calendar and notes.

### 19. Screenshots, photos and recording

Pictures become much more useful once files can come in, with part 3.

- [ ] **Draw on a screenshot.** Pen, arrow, marker, text, blur and crop right after taking it.
- [ ] **More ways to take a screenshot.** Free shape, the same area again, own name and folder, with the pointer.
- [ ] **Copy text from the screen, pick a colour, measure.** chos knows the words it draws, so text in its own windows copies exactly. Also a colour as a number, and distances.
- [ ] **Photos: crop, straighten, light, filters.** All four, and the old picture is kept.
- [ ] **Slideshow, full screen, information.** A slideshow with pause, a picture over the whole screen with F11, and its date, size and kind.
- [ ] **Gallery, albums, favourites.** Small pictures by month, albums, a heart to mark the best.
- [ ] **Open .jpg, .gif and .webp.** Worth it as soon as files can come in, with part 3. Opening large pictures must also become much quicker.
- [ ] **Record the screen without sound.** An area or window as a moving picture, with a limit on length.

### 20. Look, region and languages

For everybody who doesn't read English. Comes after part 8.

- [ ] **Other languages for menus and messages.** All texts in one table for each language, with room for longer words.
- [ ] **Own accent colour, solid panels, saved looks.** Any colour, solid panels, looks to save and load.
- [ ] **Arabic and Hebrew.** Drawing and typing from right to left, with joined letters.
- [ ] **Typing Chinese, Japanese and Korean.** The letters, and a list of words to choose from while typing.
- [ ] **Choose fonts.** Some free fonts to choose from for the desktop, the Terminal and the Text Editor.

### 21. Paint, games and extras

Nice to have. Each piece stands alone.

- [ ] **Paint: text, shapes, size and turn.** Text of any size, arrows and stars, sizing and turning a selection, size in percent.
- [ ] **Paint: layers and see-through pictures.** A list of layers, and .png files that keep see-through parts.
- [ ] **Paint: brushes, effects, rulers.** Kinds of brushes, blur and sharpen, ruler and grid, a colour by its number.
- [ ] **More patience games, hints, statistics.** Spider and FreeCell, hints, statistics, own sizes for Mine Finder.
- [ ] **Sudoku, 2048, chess.** Three more games, with chess against the computer.
- [ ] **Colours for code, several typing marks.** Colours for the usual programming languages, and typing in several places at once.
- [ ] **Headings and tables.** Show .md with headings and lists, and .csv as a table with simple sums.
- [ ] **Dictionary, whiteboard, QR code, passwords, typing tutor.** Small programs, each on its own. Passwords are only made up, not kept.
- [ ] **Draw on the screen, repeat clicks.** Draw while you explain something. Record clicks and play them back.

## What has to wait

**Phase** is the step in the [roadmap](../roadmap.md) that brings it. **None yet** means that no step covers it so far.

| What | Waits for | Phase |
|---|---|---|
| Power plans, energy saver, fans | Control over the real PC and its card | 3 and 5 |
| Reliability history over weeks | A log that stays: part 3, or a real drive | After part 3 |
| Crash reports, "Not responding", priority, pausing a program | Programs that run apart from each other | 4 |
| Device Manager, `lsusb`, `lspci`, graphs for drives and network, which program uses the network | Real devices joined to the desktop | 4 and 6 |
| Ctrl+Alt+Del screen, the real power button, choosing which system starts, Secure Boot | The first start without another system around it | 5, Secure Boot 7 |
| Setting the clock by hand or from the internet | The PC's own clock, then the network | 5 and 6 |
| A copy window with progress, speed and pause | Real drives. Copies inside chos take no time today | 6 |
| Backup, reset, recovery drive, set-up program, moving from an old PC | A second drive, and a chos that is installed | 6 and 7 |
| Camera, microphone, video calls | USB and sound drivers, and other makers' programs | Microphone 6, calls 8, camera none yet |
| Cloud folders, online accounts, shared calendars, phone link | The network, and other makers' programs | 6 and 8 |
| Encrypted drive, saved passwords, passkeys, fingerprint, face, security keys | A real drive, then programs and devices that use them | 6 and 8, fingerprint after 9 |
| Files on a real drive, USB sticks, formatting, checking and repairing, health of a drive | The drivers for drives and USB, joined to the desktop | 6 |
| Keyboard layouts (Win+Space), speed of the pointer | Our own keyboard and mouse drivers | 6 |
| Limits for children, kiosk mode, locked settings | Signing in with a password | After 6 |
| Network settings and sign, `ping`, `ipconfig`, data use, proxy, DNS, VPN | A network card that is joined to the desktop | 6 |
| Remote control and help, `ssh`, `curl`, downloads | The network | 6 and 8 |
| Screen reader, reading aloud, braille | Sound and USB | 6 and 9 |
| Several screens | Our own screen output | 6 or 9 |
| Shared folders, and sending files to devices nearby | The network | 6 |
| Signing in at the start, several people, switching user, guest | Passwords that last, an encrypted drive, and a desktop that is not tied to one account | 6 |
| Sound: volume, speakers, sounds for alarms, media keys, music, voice recorder | A working sound driver, joined to the desktop | 6 |
| Turning the monitor off, its brightness, resolution, refresh rate, colour profiles, HDR | Our own screen output | 6, HDR after 9 |
| Weather, news, maps, translator, currency | The network | 6 |
| Memory test | A start without another system around it | 7 |
| Updates, and going back to the version before | Two copies of the system on a drive | 7 |
| `git`, `python`, the real `bash` and PowerShell | The part that runs Linux and Windows programs | 8 |
| App store, installing and removing programs, `winget` and `apt` | Other makers' programs | 8 |
| PDF, e-books, `.heic`, `.svg`, disk images (ISO) | Other makers' programs, or files from outside | 8 |
| Virtual PCs and containers of your own | The part that runs Linux and Windows programs | 8 and later |
| Virus scan, warnings about unknown programs, permissions for each program, sandbox | Other makers' programs. Before that there is nothing to scan or limit | 8 |
| Web browser, e-mail, office, video player, code editor | Other makers' programs, and the network | 8 |
| Work account, work rules, certificates | Signing in and the network | 8 |
| Installing more fonts | Files from outside (part 3), and drawing letters straight from font files | 9 |
| Typing by voice, live captions, voice control | A microphone and speech recognition | After 9 |
| Hibernate and fast start | A real drive, and the same work as for sleep | None yet, after 6 |
| Sleep and waking up | The kernel must save the card's memory and start the card again | None yet, after 6 |
| Using the drive when memory is full | A real drive | None yet, after 6 |
| Printers, scanners, saving as PDF | A connection to the printer, and a printing system | None yet, 8 fits best |
| Touchscreen, pen, touchpad gestures, game controllers | Drivers of our own | None yet, 8 fits best |
| Wi-Fi, Bluetooth, flight mode, hotspot | Drivers of our own | None yet |
