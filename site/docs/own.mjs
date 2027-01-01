// Our own pages of the guide, in both languages: the start, the languages, and the scripts whose makers wrote no page.
// A script here: id, [Arabic, English] name, what it does, notes, and its commands: [how it is typed, who may, Arabic, English].
const A = ["الأدمن", "admins"], E = ["الكل", "everyone"];
export const SCRIPTS = [
  ["anime", ["عارض الحركات", "Animation viewer"], ["نافذة تتصفح فيها حركات اللعبة وتشغلها على شخصيتك، وتنسخ سطر الكود اللي يشغلها. تفيدك وأنت تختار حركات لسكربتك.", "A window to browse the game's animations, play one on your character, and copy the line of code that plays it. Useful when you pick animations for a script."], ["مين يقدر يستخدمه ولغته من `config.luau`.", "Who may use it, and its language, are in `config.luau`."],
    [["/anime", A, "يفتح النافذة أو يقفلها", "Opens or closes the window"], ["/anime stop", A, "يوقف الحركة", "Stops the animation"], ["/anime <dictionary> <clip>", A, "يشغل حركة باسمها", "Plays one by its name"]]],
  ["bug", ["بلاغات المختبرين", "Testers' reports"], ["بلاغ عن خلل ينحفظ بالسيرفر مع مكان اللاعب. سيرفر RP يستخدم `nextm_bug` بداله.", "A report of a fault, kept on the server with where the player was. A roleplay server uses `nextm_bug` instead."], null,
    [["/bug <what happened>", E, "يرسل بلاغ، واحد كل 20 ثانية", "Sends a report, one every 20 seconds"], ["/bugs", A, "آخر البلاغات، تطلع بكونسول السيرفر", "The latest reports, in the server's console"]]],
  ["car", ["سيارة سريعة", "A car at once"], ["سيارة قدامك يشوفها الكل. سيرفر RP عنده `/car` و`/dv` من `nextm_core` بدالها.", "A car in front of you that everyone sees. A roleplay server has the `/car` and `/dv` of `nextm_core` instead."], ["سيارة وحدة لكل لاعب، و3 ثواني بين طلب وطلب.", "One car a player, and three seconds between two requests."],
    [["/car [model]", E, "يجيب سيارة. بدون اسم: `tulip`", "Brings a car. Without a name: `tulip`"], ["/dv", E, "يشيل سيارتك", "Takes your car away"]]],
  ["car-tools", ["تصليح وقلب السيارة", "Repair and flip"], ["يصلح السيارة اللي تسوقها أو يعدلها إذا انقلبت.", "Repairs the car you drive, or puts it back on its wheels."], ["وقف السيارة أول.", "Stop the car first."],
    [["/fix", A, "يصلح سيارتك", "Repairs your car"], ["/flip", A, "يعدل السيارة المقلوبة", "Turns an overturned car upright"]]],
  ["chat", ["الشات الأساسي", "The plain chat"], ["شات السيرفر العادي. سيرفر RP يستخدم `nextm_chat` بداله، وهو مطفي هناك.", "The plain chat. A roleplay server uses `nextm_chat` instead, and this one is off there."], ["اضغط T وابدأ بشرطة `/` للأوامر. زر Tab يكمل الأمر والاسم.", "Press T, and start with `/` for a command. Tab completes commands and names."],
    [["/help [command]", E, "كل الأوامر، أو شرح أمر واحد", "Every command, or how one is typed"], ["/clear", E, "يفضي الشات عندك", "Empties your chat"], ["/me <action>", E, "فعل يشوفه الكل", "An action everyone reads"], ["/l <text>", E, "كلام للي قريبين منك (40 متر). مثله `/near`", "To those within 40 metres. The same: `/near`"], ["/w <#id> <text>", E, "همس للاعب واحد. مثله `/whisper` و`/msg`", "A whisper to one player. The same: `/whisper` and `/msg`"], ["/r <text>", E, "رد على آخر همس", "Answers the last whisper"], ["/players", E, "أسماء اللاعبين وأرقامهم", "Names and numbers of the players"], ["/say <text>", A, "كلام باسم السيرفر", "Speaks as the server"], ["/tag text <word>", A, "لقبك قبل اسمك بالشات", "Your tag before your name in the chat"], ["/zone [#id] <0-999>", A, "ينقلك أو ينقل لاعب لنسخة ثانية من العالم", "Moves you or a player to a separate copy of the world"]]],
  ["crash", ["تقارير الكراش", "Crash notes"], ["إذا كرشت لعبة أحد، يوصل للسجل نوع الكراش فقط. بدون نصوص من جهازه.", "When a game crashes, its kind goes to the server's log. No text from the player's PC."], null, []],
  ["crews", ["الكروات والمناطق", "Crews and turf"], ["كروات للفري روم: أعضاء الكرو ما يضرون بعض ويشوفون بعض على الخريطة، ويتنافسون على المناطق.", "Crews for free roam: members can't hurt each other, see each other on the map, and fight over turf."], ["الكرو ياخذ المنطقة إذا وقف فيها 60 ثانية.", "A crew takes a turf by holding it for 60 seconds."],
    [["/crew create <name>", E, "يسوي كرو", "Makes a crew"], ["/crew invite <id>", E, "يدعو لاعب", "Invites a player"], ["/crew join <name>", E, "يدخل كرو دعاك", "Joins a crew that invited you"], ["/crew leave", E, "يطلعك من الكرو", "Leaves the crew"], ["/crew kick <id>", E, "يطرد عضو", "Puts a member out"], ["/c <text>", E, "كلام للكرو بس", "Talks to your crew"], ["/turf", E, "المناطق ومين ماسكها", "Who holds which turf"], ["/turf add <metres> <name>", A, "منطقة جديدة مكان وقوفك", "A new turf where you stand"], ["/turf remove <name>", A, "يشيل منطقة", "Takes a turf away"]]],
  ["dialogs", ["القوائم والنوافذ", "Menus and dialogs"], ["يرسم القوائم والنماذج للسكربتات الثانية، ومنها قوائم `ox_lib` حقت سكربتات FiveM. خله شغال إذا عندك سكربت منها.", "Draws menus and forms for other scripts, among them the `ox_lib` menus of FiveM scripts. Keep it running if you have one of those."], null, []],
  ["events", ["فعاليات تلقائية", "Events by themselves"], ["كل كم دقيقة فعالية على الخريطة: سباق، أو تجمع سيارات، أو مطلوب.", "Every few minutes something on the map: a race, a car meet or a bounty."], ["ما تبدأ إلا بعد `/event on`.", "Nothing starts before `/event on`."],
    [["/event", E, "وش شغال الحين ومتى الجاي", "What is on, and when the next one comes"], ["/event on|off", A, "يشغلها أو يطفيها", "Turns them on or off"], ["/event now [race|meet|bounty]", A, "يبدأ فعالية الحين", "Starts one now"], ["/event every <minutes>", A, "كم دقيقة بين كل فعالية", "Minutes between two of them"], ["/event spot add|remove|list", A, "أماكن الفعاليات", "Where they are held"]]],
  ["flight", ["سجل الأخطاء", "Fault recorder"], ["بعد كراش أو بلاغ، ترسل اللعبة آخر 90 ثانية من أرقام عالم اللعبة للسجل عشان ينعرف السبب.", "After a crash or a report, the game sends its last 90 seconds of game-world numbers to the log, to find the cause."], null, []],
  ["god", ["عدم الموت والنجوم", "God mode and wanted"], ["أدوات للأدمن: ما يتضرر، وبدون نجوم.", "For admins: no damage, and no wanted level."], ["تنطفي إذا طلعت من السيرفر أو انشالت منك الأدمنية.", "They go off when you leave or stop being an admin."],
    [["/god [on|off]", A, "ما تتضرر", "You can't be hurt"], ["/clearwanted", A, "يشيل نجومك", "Clears your stars"], ["/neverwanted [on|off]", A, "الشرطة تتجاهلك", "The police ignore you"], ["/kill", E, "يموت شخصيتك", "Kills your own character"], ["/kill <player>", A, "لاعب ثاني بالاسم أو `#id`، و`@a` الكل", "Someone else by name or `#id`; `@a` is everyone"]]],
  ["moderation", ["إدارة اللاعبين", "Moderation"], ["الطرد والباند والقائمة البيضاء والنقل والمراقبة. أسهل من الشات: صفحة «اللاعبين» في لوحة السيرفر.", "Kicks, bans, the whitelist, moving people and watching them. Easier than the chat: the Players page of the server's panel."], ["هذي الأوامر لأدمن السيرفر (`admin add` في الكونسول)، مو لرتب `nextm_core`.", "These are for the server's own admins (`admin add` in the console), not for the staff groups of `nextm_core`."],
    [["/announce <message>", A, "إعلان للكل", "A notice to everyone"], ["/kick <#id> [reason]", A, "يطرد لاعب", "Removes a player"], ["/ban <#id> [length] [reason]", A, "باند. المدة مثل `30m` أو `12h` أو `7d`، وبدونها دائم", "Bans a player. Length: `30m`, `12h` or `7d`; without one it is for good"], ["/bans", A, "قائمة الباندات", "The list of bans"], ["/unban <number>", A, "يفك باند برقمه من القائمة", "Lifts a ban by its number on the list"], ["/whitelist [on|off|add|remove|refused]", A, "القائمة البيضاء", "The whitelist"], ["/goto <#id>", A, "تروح للاعب", "Goes to a player"], ["/bring <#id>", A, "تدعو لاعب عندك", "Invites a player over"], ["/acceptbring <#id> <code>", E, "تقبل دعوة الأدمن", "Accepts that invitation"], ["/move <who> <to>", A, "ينقل لاعب عند لاعب", "Moves one player to another"], ["/spectate [#id|list]", A, "تراقب لاعب وما يشوفك. بدون رقم: توقف", "Watches a player unseen. Without a number: stops"]]],
  ["nextm_admin", ["طيران الأدمن", "Admin flight"], ["`/noclip` لأدمن السيرفر، حتى لو `nextm_core` مو شغال.", "`/noclip` for the server's admins, even without `nextm_core`."], ["W A S D للحركة، المسافة فوق، Ctrl تحت، Shift أسرع. انزل للأرض قبل ما تطفيه.", "W A S D to move, Space up, Ctrl down, Shift faster. Fly down before you switch it off."],
    [["/noclip", A, "يشغل الطيران أو يطفيه", "Flight on or off"]]],
  ["nextm_catch", ["صيد سنارة اللعبة", "The game's own rod"], ["يخبر `nextm_fishing` أي سمكة صادها اللاعب بسنارة اللعبة نفسها، فتنزل في حقيبته. إعداداته في `nextm_fishing`.", "Tells `nextm_fishing` which fish was caught with the game's own rod, so it goes in the player's pockets. Its settings are in `nextm_fishing`."], ["مكتوب بـLua العادي مع `fxmanifest.lua`، لأن المنصة ما تطلع السمك إلا لهذا النوع.", "Written in plain Lua with an `fxmanifest.lua`: the platform shows the fish only to that kind of script."], []],
  ["nextm_ground", ["الأغراض على الأرض", "Things on the ground"], ["اللي يرميه اللاعب يطلع كمجسم حقيقي على الأرض. بدونه تطلع كلمة «خذ» بس.", "What a player drops lies there as a real object. Without it there is only the prompt."], ["شكل كل غرض في `config.lua`.", "Which object an item is: `config.lua`."], []],
  ["nextm_rear", ["مؤخرة السيارة", "Back of a car"], ["يقول لـ`nextm_core` وين شنطة السيارة وكم طولها، عشان يطلع زر الشنطة بمكانه الصح. خله شغال.", "Tells `nextm_core` where a car's back is and how long the car is, so the trunk's prompt stands in the right place. Keep it running."], ["مكتوب بـLua العادي مع `fxmanifest.lua`، لأن المنصة ما تعطي مقاسات السيارة إلا لهذا النوع.", "Written in plain Lua with an `fxmanifest.lua`: the platform gives a car's size only to that kind of script."], []],
  ["nextm_apartments_bed", ["غرفة نوم الشقة", "The apartment's bedroom"], ["مجسم غرفة النوم حق [nextm_apartments](/docs/nextm_apartments). لازم يبقى شغال معه.", "The bedroom's model for [nextm_apartments](/docs/nextm_apartments). It has to stay running beside it."], null, []],
  ["nextm_apartments_living", ["صالة الشقة", "The apartment's living room"], ["مجسم الصالة والحمام حق [nextm_apartments](/docs/nextm_apartments). لازم يبقى شغال معه.", "The living room's and bathroom's models for [nextm_apartments](/docs/nextm_apartments). It has to stay running beside it."], null, []],
  ["nextm_status", ["حالة السيرفر", "Server status"], ["يعطي اللانشر عدد اللاعبين وأسماءهم والبنق ومدة التشغيل. بدون آيبي وبدون أسماء الشخصيات.", "Gives the launcher the players' names, count and ping, and how long the server has run. No IPs and no character names."], null, []],
  ["passive", ["الوضع السلمي", "Passive mode"], ["وضع سلمي، ومناطق آمنة، وإطفاء القتال بالسيرفر كله.", "Passive mode, safe zones, and a switch for fighting on the whole server."], ["يشتغل بعد 10 ثواني، وما يشتغل إذا ضربت أحد قبل أقل من 60 ثانية.", "It starts after 10 seconds, and not within 60 seconds of hitting someone."],
    [["/passive [on|off]", E, "ما تضر أحد ولا أحد يضرك", "You can't hurt anyone, nor they you"], ["/safezone add <metres> <name>", A, "منطقة آمنة حولك", "A safe zone around you"], ["/safezone remove <name>", A, "يشيل منطقة", "Takes one away"], ["/safezone list", A, "كل المناطق", "All of them"], ["/pvp [on|off]", A, "القتال مسموح بالسيرفر أو لا", "Whether players can hurt each other"]]],
  ["peds", ["قائمة F3", "The F3 menu"], ["قائمة السيارات والشخصيات والأسلحة للفري روم. سيرفر RP ما يحتاجها.", "The menu of cars, characters and weapons for free roam. A roleplay server doesn't need it."], ["زر F3 يفتحها.", "F3 opens it."],
    [["/ped", E, "يفتح القائمة أو يقفلها", "Opens or closes the menu"], ["/ped reset", E, "يرجع شكلك الأصلي", "Your own look again"]]],
  ["playerblips", ["اللاعبين على الخريطة", "Players on the map"], ["علامات للاعبين القريبين على الرادار والخريطة.", "Marks for nearby players on the radar and the map."], null, [["/blips [on|off|status]", E, "يشغل العلامات عندك أو يطفيها", "Turns the marks on or off for you"]]],
  ["race", ["السباقات", "Races"], ["سباقات سيارات بنقاط تفتيش وعد تنازلي وترتيب نهاية.", "Car races with checkpoints, a countdown and an order of arrival."], ["عشان تسوي سباق: `/race new`، بعدها `/race cp` عند كل نقطة، وبعدها `/race save`.", "To make one: `/race new`, then `/race cp` at each checkpoint, then `/race save`."],
    [["/race list", E, "السباقات الموجودة", "The races there are"], ["/race join", E, "تدخل السباق", "Joins the race"], ["/race leave", E, "تطلع منه", "Leaves it"], ["/race status", E, "وش صاير فيه", "How it is going"], ["/race new <name>", A, "سباق جديد", "A new race"], ["/race cp", A, "نقطة تفتيش مكانك", "A checkpoint where you are"], ["/race undo", A, "يشيل آخر نقطة", "Takes the last one away"], ["/race edit <name>", A, "تعدل سباق محفوظ", "Changes a saved race"], ["/race car <model>", A, "السيارة اللي يتسابقون فيها", "The car they race in"], ["/race time <hh:mm>", A, "وقت السباق", "The time of day in it"], ["/race weather <name>", A, "جو السباق", "The weather in it"], ["/race ghost on|off", A, "السيارات تمر من بعض", "Cars pass through each other"], ["/race solid <seconds>", A, "كم ثانية بعد البداية قبل ما تتصادم السيارات", "Seconds after the start before cars collide"], ["/race air on|off", A, "سباق طيارات، نقاطه بالسماء", "A plane race, with its checkpoints in the sky"], ["/race organizer [start]", A, "مكان المنظم", "Where the organizer stands"], ["/race save", A, "يحفظه", "Keeps it"], ["/race start", A, "يبدأ السباق", "Starts it"], ["/race end", A, "ينهيه", "Ends it"], ["/race delete <name>", A, "يحذف سباق", "Deletes a race"]]],
  ["radio", ["إذاعة السيرفر", "The server's station"], ["إذاعة خاصة بسيرفرك تشتغل في سيارات اللاعبين. غير `nextm_radio` حق اللاسلكي.", "Your own radio station in the players' cars. Not the walkie-talkie: that is `nextm_radio`."], ["حط رابط البث في `config.luau`، بعدها `start radio`.", "Put the stream's address in `config.luau`, then `start radio`."],
    [["/radio [on|off]", E, "سيارتك على إذاعة السيرفر. مع `nextm_radio` الأمر يصير للاسلكي", "Tunes your car to it. With `nextm_radio` running, the command is the walkie-talkie's"], ["/station", A, "حالة الإذاعة وكم يسمعها", "How it is doing, and how many hear it"]]],
  ["roster", ["قائمة اللاعبين", "Player list"], ["أسماء اللاعبين وأرقامهم على الشاشة.", "The players and their numbers, on the screen."], ["زر الشرطة المائلة الخلفية (تحت Esc) يفتحها.", "The backtick key, under Esc, opens it."], [["/roster", E, "يفتح القائمة أو يقفلها", "Opens or closes the list"]]],
  ["save", ["حفظ المكان", "Save the place"], ["يرجع لاعب الفري روم لمكانه وشكله. سيرفر RP يحفظها من `nextm_core`.", "Puts a free-roam player back where they were, with their look. On a roleplay server `nextm_core` does it."], null, []],
  ["sprint", ["سباق سريع", "Quick race"], ["سباق من مكانك لعلامتك على الخريطة، من 0.4 إلى 8 كيلو.", "A race from where you stand to your map marker, 0.4 to 8 km."], ["القريبين منك عندهم 30 ثانية يدخلون.", "Those near you have 30 seconds to join."], [["/sprint", E, "يبدأ السباق", "Starts one"], ["/sprint join", E, "تدخل سباق بدأ جنبك", "Joins one near you"], ["/sprint leave", E, "تطلع منه", "Leaves it"]]],
  ["stats", ["أرقام السلاسة", "Smoothness numbers"], ["يكتب في السجل كيف تشوف كل لعبة حركة الباقين. أرقام بس.", "Writes in the log how smoothly each game shows the others. Numbers only."], null, []],
  ["traffic", ["الزحمة المشتركة", "Shared traffic"], ["اللاعبين القريبين من بعض يشوفون نفس السيارات الماشية.", "Players near each other see the same moving cars."], ["كمية الزحمة من `server.toml`: `traffic` و`people`.", "How much there is: `traffic` and `people` in `server.toml`."], []],
  ["traffic-cleanup", ["تنظيف الزحمة", "Clearing traffic"], ["يشيل السيارات المتروكة والعالقة، ويخفف الزحمة إذا امتلأ السيرفر.", "Takes away stuck and abandoned cars, and thins traffic when the server is busy."], ["مطفي لين تكتب `/trafficclean on`، وبعدها يبقى شغال.", "Off until `/trafficclean on`, and then it stays on."], [["/trafficclean", A, "وش يسوي الحين", "What it is doing"], ["/trafficclean on|off", A, "يشغله أو يطفيه", "On or off"], ["/trafficclean set <name> <number>", A, "يغير إعداد", "Changes a setting"], ["/trafficclean reset", A, "يرجع الأصل", "Back to the defaults"]]],
  ["voice", ["الصوت القريب", "Voice nearby"], ["كلام بالمايك يسمعه القريب منك: همس 8 متر، عادي 30، صراخ 60.", "Talking by microphone to those near you: whisper 8 metres, normal 30, shout 60."], ["المسافات في `resource.toml` حق السكربت.", "The distances are in the script's `resource.toml`."],
    [["/voice", E, "إعدادات الصوت", "The voice settings"], ["/voicerange whisper|normal|shout", E, "كم يوصل صوتك", "How far you are heard"], ["/voicemute <#id> [reason]", A, "يكتم صوت لاعب عن الكل، ويبقى مكتوم لو طلع ورجع", "Mutes a player for everyone. Leaving does not lift it"], ["/voiceunmute <#id>", A, "يرجع صوته", "Lets them be heard again"], ["/voicemutes [id]", A, "مين كاتم مين", "Who has muted whom"]]],
  ["waypoint", ["التنقل", "Getting around"], ["تروح لعلامتك على الخريطة أو للاعب أو لإحداثيات، وتدعو أصحابك عندك.", "Goes to your map marker, a player or coordinates, and asks friends to come."], ["صاحب السيرفر يقدر يقفل التنقل على اللاعبين.", "The owner can turn this off for players."],
    [["/tp", E, "لعلامتك على الخريطة", "To your marker"], ["/tp <player>", E, "عند لاعب", "To a player"], ["/tp <x> <y> <z>", A, "لإحداثيات", "To coordinates"], ["/pos", E, "مكانك بالإحداثيات", "Where you are"], ["/meet [#id]", E, "تدعو الكل، أو لاعب واحد، لعلامتك", "Asks everyone, or one player, to your marker"], ["/meet go", E, "تقبل الدعوة", "Accepts it"], ["/meet off", E, "تلغيها", "Ends it"]]],
  ["weapons", ["الأسلحة", "Weapons"], ["أسلحة من قائمة السيرفر للفري روم. سيرفر RP يعطيها كأغراض من `nextm_core`.", "Weapons from the server's list, for free roam. On a roleplay server they are items of `nextm_core`."], null, [["/weapon", A, "أنواع الأسلحة", "The kinds there are"], ["/weapon <name>", A, "ياخذ سلاح باسمه", "Takes one by its name"]]],
];

/** What the framework's own page of commands leaves out. */
export const MORE = [["/shop", ["admin", "admin"], "قائمة تضيف محل أو بنك أو كراج مكان وقوفك", "A menu that adds a shop, a bank or a garage where you stand"], ["/units kmh|mph|auto", E, "العداد بالكيلو أو الميل", "Your speedometer in km/h or mph"], ["/gamehud", ["admin", "admin"], "يطلع واجهة اللعبة الأصلية عندك أو يخفيها للمقارنة", "The game's own HUD on your screen, on or off, to compare"], ["/hudscan", ["admin", "admin"], "يسجل أجزاء واجهة اللعبة. مرة ثانية: القائمة في سجل السيرفر", "Notes which parts of the game's HUD show. Again: the list, in the server's log"], ["/hudhide <part>", ["admin", "admin"], "يخفي جزء منها عندك", "Hides one of those parts for you"]];

export const PAGES = {
  start: { ar: `# ابدأ من هنا

من الصفر لين سيرفرك شغال وتلعب فيه مع ناسك.

> حمّل اللانشر من صفحة [العب](/play). لا تحمله من أي مكان ثاني.

## وش تحتاج

- كمبيوتر ويندوز.
- نسختك الأصلية من GTA VI.
- بورت Vodka أو Tequila. واحد منهم يكفي.

## تجهز اللانشر

1. فك ضغط الملف كامل في مجلد لحاله، وافتح \`NextM.exe\`.
2. إذا طلعت لك شاشة ويندوز الزرقاء: \`More info\` ثم \`Run anyway\`. تطلع لأن البرنامج مو موقّع.
3. افتح «البورت» (\`Port\`)، اضغط \`Link the port\`، واختار ملف اللانشر حق بورتك: \`vodka-launcher.exe\` أو \`tequila-launcher.exe\`.
4. من «الإعدادات» (\`Settings\`) اكتب اسمك، من 3 إلى 16 حرف إنقليزي.

## تلعب على Tequila

1. افتح Tequila نفسه مرة وحدة، وحدد فيه مجلد اللعبة، وتأكد إن اللعبة تشتغل منه.
2. سكّره. افتح «البورت» (\`Port\`) في NextM، واضغط \`Link the port\`، واختار \`tequila-launcher.exe\`.
3. ادخل السيرفر عادي. أول مرة تاخذ وقت أطول شوي، لأن NextM يجهّز نسخته من Tequila.

- نسختك من Tequila ما تتغير، وتخزيناتك وإعداداتك نفسها. إذا حدّثت Tequila، نسخة NextM تتحدث معه.
- موداتك ما تشتغل داخل السيرفر. تشتغل إذا فتحت Tequila لحاله.
- داخل السيرفر يشتغل العرض العادي (\`Classic\`)، مو \`Native\`.
- عندك Vodka و Tequila مع بعض؟ اربط الاثنين من نفس الصفحة، واضغط \`Use this one\` على اللي تبيه.

## تدخل سيرفر

- من القائمة: افتح «السيرفرات» (\`Servers\`)، اختار سيرفر، واضغط \`Join\`.
- سيرفر خويك: \`Servers\` ثم «ادخل بالعنوان» (\`Join by address\`)، والصق العنوان اللي أرسله لك.

اللعبة تشتغل وتدخلك بنفسها.

## تسوي سيرفرك

1. افتح «سوّ سيرفرك» (\`Host server\`).
2. اكتب اسم السيرفر، واختار مين يدخل.
3. اضغط \`Save & start\`. إذا سألك جدار الحماية حق ويندوز اضغط \`Allow\`.
4. اضغط \`Play here\` وتدخل سيرفرك، وأنت الأدمن فيه.
5. عشان خويك يدخل: \`Copy the address\` وأرسله له.

| مين يدخل | وش يعني |
|---|---|
| \`This PC\` | أنت بس، من نفس الجهاز |
| \`Friends\` | اللي تعطيه العنوان. ما يطلع في القائمة |
| \`Everyone\` | الكل. يطلع في قائمة اللانشر وفي صفحة [السيرفرات](/servers) |

السيرفر شغال طول ما NextM مفتوح. إذا سكّرته يحفظ ويقفل.

العنوان هو آيبي بيتك. لا ترسله إلا لناس تعرفهم.

## أول ما تدخل سيرفرك

السيرفر رول بلاي جاهز: شخصيات وفلوس ووظايف وشرطة وإسعاف وبنك وبيوت وجوال. البنك والقراج والمحلات والورشة والشقة محطوطة على الماب من البداية، والباقي تحطه أنت بالمكان اللي يعجبك.

1. سوّ شخصيتك.
2. اكتب \`/place\` ثم \`What's missing\`: تطلع لك الأماكن الناقصة، مثل المستشفى ومحل الملابس ومركز الشرطة.
3. وقف بالمكان واختار \`Put one here\`. الشرح: [الأماكن](/docs/core-places).
4. \`/admin\` فيها كل أدوات الإدارة: لاعبين، فلوس، أغراض، سيارات.
5. تعطي نفسك وظيفة: \`/setjob me police 4\` ثم \`/duty\`.
6. تسوي بيوت للبيع والإيجار: \`/homes\`. الشرح: [البيوت](/docs/nextm_homes).

## الأزرار

| الزر | وش يسوي |
|---|---|
| \`F1\` | القائمة: السيارة، الحركات، الناس، البطاقة، المفاتيح |
| \`F5\` | أوامر وظيفتك |
| \`Tab\` | الحقيبة |
| \`P\` | الجوال |
| \`F6\` | الراديو. تتكلم فيه بـ\`Caps Lock\` |
| \`N\` | تتكلم بالمايك للقريب منك |
| \`E\` | تستخدم اللي قدامك |
| \`L\` | تقفل سيارتك وتفتحها |
| \`M\` | الماب |
| \`T\` | الشات |
| \`U\` | يخفي الشاشة ويرجعها |
| \`F9\` | كونسول اللعبة، وفيه الأخطاء |

كل الأوامر ولمين كل واحد: [كل الأوامر](/docs/commands).

## ملفات السيرفر

من \`Host server\` اضغط \`Open the folder\`: يفتح لك مجلد السكربتات.

| الملف | وش هو |
|---|---|
| \`resources\` | السكربتات، كل سكربت مجلد |
| \`server.toml\` | إعدادات السيرفر |
| \`data\` | قاعدة البيانات: الشخصيات والفلوس والأماكن. انسخ المجلد والسيرفر مقفل عشان يكون عندك احتياط |
| \`admins.txt\` | أدمنية السيرفر |
| \`server.key\` | مفتاح سيرفرك. لا تعطيه أحد |

إذا قالت لك صفحة «شوف نافذة السيرفر» أو «كونسول السيرفر» فهي آخر السطور في \`Host server\`. والأوامر اللي تنكتب فيها تحتاج السيرفر اللي له لوحة، تحت.

عدلت إعداد في سكربت؟ اضغط \`Save & restart\`. وكل سكربت إعداداته مكتوبة في صفحته هنا.

## شيء ما اشتغل؟

| اللي تشوفه | الحل |
|---|---|
| \`Play here\` مطفي | انتظر لين يكتب \`Running\`، وسكّر اللعبة إذا كانت مفتوحة، وتأكد إن البورت مربوط من \`Port\` |
| خويك ما يقدر يدخل | لازم \`Friends\` أو \`Everyone\`، ولازم يكتب إن الدخول مفتوح. إذا كتب إنه مقفل افتح \`30120\` نوعه UDP من الراوتر |
| فتحت المنفذ وما ضبط | شركة النت أحياناً تعطي أكثر من بيت نفس الآيبي. اطلب منهم آيبي خاص، أو خل خويك هو يسوي السيرفر |
| السيرفر ما طلع بالقائمة | اختار \`Everyone\`، وشوف آخر السطور في صفحة \`Host server\`، تقول لك ليش |
| \`The folder "server" is not beside NextM\` | فك ضغط الملف كامل مرة ثانية، وخل المجلد \`server\` جنب \`NextM.exe\` |
| الأمر يقول ما عندك صلاحية | الأمر للإدارة أو لوظيفة معينة. لمين كل أمر: [كل الأوامر](/docs/commands) |
| ما فيه مستشفى أو محل ملابس | ما انحط للحين: \`/place\` ثم \`What's missing\` |
| الجوال أو الراديو ما يفتح | لازم يكون معك بالحقيبة. الأدمن يعطيك: \`/giveitem me phone\` و \`/giveitem me radio\` |
| ما أحد يسمعك | شوف المايك من \`In game\` باللانشر، وامسك \`N\` وأنت تتكلم |
| شيء ثاني | \`/bugs\` تعرض آخر الأخطاء. جرّب من صفحة [التجارب](/test) وأرسل البلاغ بتكت بالديسكورد |

## سيرفر ما يطفى

عشان سيرفر يشتغل 24 ساعة بدون اللانشر فيه ملف سيرفر لحاله، ولوحته في المتصفح: \`http://127.0.0.1:30190\` من نفس الجهاز. حمّله من صفحة [سوّ سيرفرك](/host)، فك ضغطه في مجلد لحاله، وافتح \`NextM-Server.exe\`.

| الرتبة باللوحة | وش تقدر |
|---|---|
| أونر | كل شيء |
| أدمن | كل شيء إلا الأدمنية واسترجاع النسخ |
| مشرف | تحذير وطرد وباند وإعلان |
| مشاهد | يشوف بس |

وفي كونسول اللوحة تكتب هذي، بدون شرطة:

| الأمر | وش يسوي |
|---|---|
| \`refresh\` | يلقى السكربتات الجديدة |
| \`start <name>\` | يشغل سكربت |
| \`stop <name>\` | يوقف سكربت |
| \`restart <name>\` | يعيد تشغيله بعد التعديل |
| \`restart\` | يعيد تشغيل السيرفر كله بعد 30 ثانية. \`restart now\`: فوراً |
| \`admin add <id>\` | يخلي لاعب أدمن السيرفر |
| \`stop\` | يحفظ ويقفل السيرفر |

بعدها: [اللغات وإضافة سكربت](/docs/languages)، أو [كل الأوامر](/docs/commands).
`, en: `# Start here

From nothing to a server that runs, with you and your people on it.

> Get the launcher on the [Play](/play) page. Don't take it from anywhere else.

## What you need

- A Windows PC.
- Your own copy of GTA VI.
- The Vodka or Tequila port. One of them is enough.

## Setting up the launcher

1. Unpack the whole zip into a folder of its own, and open \`NextM.exe\`.
2. If Windows shows its blue screen: \`More info\`, then \`Run anyway\`. It shows because the program is not signed.
3. Open \`Port\`, press \`Link the port\`, and choose your port's launcher: \`vodka-launcher.exe\` or \`tequila-launcher.exe\`.
4. In \`Settings\` type your name, 3 to 16 English letters.

## Play on Tequila

1. Open Tequila itself once, pick the game folder in it, and make sure the game runs from there.
2. Close it. In NextM open \`Port\`, press \`Link the port\` and choose \`tequila-launcher.exe\`.
3. Join a server as usual. The first time takes a little longer: NextM is getting its own copy of Tequila ready.

- Your Tequila is not changed, and your saves and settings are the same ones. When you update Tequila, NextM's copy follows.
- Your mods do not run on a server. They run when you open Tequila on its own.
- On a server the \`Classic\` renderer is used, not \`Native\`.
- Have both Vodka and Tequila? Link both on that page and press \`Use this one\` on the one you want.

## Joining a server

- From the list: open \`Servers\`, choose one and press \`Join\`.
- A friend's: \`Servers\`, then \`Join by address\`, and paste the address they sent you.

The game starts and puts you on it by itself.

## Hosting your own

1. Open \`Host server\`.
2. Type the server's name and choose who can join.
3. Press \`Save & start\`. If the Windows firewall asks, press \`Allow\`.
4. Press \`Play here\`: you are on your server, and you are its admin.
5. For a friend to join: \`Copy the address\` and send it to them.

| Who can join | What it means |
|---|---|
| \`This PC\` | Only you, on the same PC |
| \`Friends\` | Whoever you give the address to. It is not on the list |
| \`Everyone\` | Anyone. It is on the launcher's list and on the [Servers](/servers) page |

The server runs while NextM is open. When you close it, it saves and stops.

The address is your home's IP. Send it only to people you know.

## The first time on your server

It is a roleplay server, ready to play: characters, money, jobs, police, ambulance, bank, homes and a phone. The bank, garage, shops, workshop and apartment are on the map from the start. The rest you put where you like.

1. Make your character.
2. Type \`/place\`, then \`What's missing\`: it lists the places that are not there yet, such as the hospital, the clothes shop and the police station.
3. Stand there and choose \`Put one here\`. More: [Places](/docs/core-places).
4. \`/admin\` has every tool of the staff: players, money, items, cars.
5. To give yourself a job: \`/setjob me police 4\`, then \`/duty\`.
6. To make homes for sale and rent: \`/homes\`. More: [Homes](/docs/nextm_homes).

## Keys

| Key | What it does |
|---|---|
| \`F1\` | The menu: car, emotes, people, card, keys |
| \`F5\` | Your job's actions |
| \`Tab\` | The bag |
| \`P\` | The phone |
| \`F6\` | The radio. Talk on it with \`Caps Lock\` |
| \`N\` | Talk by microphone to those near you |
| \`E\` | Use what is in front of you |
| \`L\` | Lock and unlock your car |
| \`M\` | The map |
| \`T\` | The chat |
| \`U\` | Hides the HUD and shows it again |
| \`F9\` | The game's console, with its errors |

Every command and who may use it: [Every command](/docs/commands).

## The server's files

On \`Host server\` press \`Open the folder\`: the scripts' folder opens.

| File | What it is |
|---|---|
| \`resources\` | The scripts, a folder each |
| \`server.toml\` | The server's settings |
| \`data\` | The database: characters, money and places. Copy this folder while the server is off to have a backup |
| \`admins.txt\` | The server's admins |
| \`server.key\` | Your server's key. Give it to nobody |

When a page says "look at the server's window" or console, it means the last lines on \`Host server\`. Commands typed there need the server with a panel, below.

Changed a setting of a script? Press \`Save & restart\`. Each script's settings are on its page here.

## Something doesn't work?

| What you see | What to do |
|---|---|
| \`Play here\` is grey | Wait until it says \`Running\`, close the game if it is open, and check that the port is linked on \`Port\` |
| Your friend can't get in | It has to be \`Friends\` or \`Everyone\`, and it has to say the way in is open. If it says closed, open \`30120\` UDP on your router |
| The port is open and it still fails | Some internet providers share one address between homes. Ask yours for a public IP, or let your friend host |
| The server is not on the list | Choose \`Everyone\`, and read the last lines on \`Host server\`: they say why |
| \`The folder "server" is not beside NextM\` | Unpack the whole zip again and keep the \`server\` folder beside \`NextM.exe\` |
| A command says you may not | It is for the staff or for one job. Who may use each: [Every command](/docs/commands) |
| There is no hospital or clothes shop | It is not placed yet: \`/place\`, then \`What's missing\` |
| The phone or the radio doesn't open | It has to be in your bag. An admin gives it: \`/giveitem me phone\` and \`/giveitem me radio\` |
| Nobody hears you | Check the microphone on the launcher's \`In game\` page, and hold \`N\` while you talk |
| Something else | \`/bugs\` lists the latest faults. Go through the [Test](/test) page and send its report in a ticket on Discord |

## A server that is always on

For a server that runs day and night without the launcher there is a server program of its own, with a panel in the browser: \`http://127.0.0.1:30190\`, on the same PC. Get it on the [Host](/host) page, unpack it into a folder of its own, and open \`NextM-Server.exe\`.

| Role on the panel | What it may do |
|---|---|
| Owner | Everything |
| Admin | Everything but the team and restoring backups |
| Moderator | Warn, kick, ban and announce |
| Viewer | Look |

On the panel's console you type these, without a slash:

| Command | What it does |
|---|---|
| \`refresh\` | Finds new scripts |
| \`start <name>\` | Starts a script |
| \`stop <name>\` | Stops a script |
| \`restart <name>\` | Starts it again after a change |
| \`restart\` | Restarts the whole server in 30 seconds. \`restart now\`: at once |
| \`admin add <id>\` | Makes a player an admin of the server |
| \`stop\` | Saves and closes the server |

Next: [languages, and adding a script](/docs/languages), or [every command](/docs/commands).
` },
  languages: { ar: `# اللغات وإضافة سكربت

## بأي لغة

| اللغة | لوش تستخدمها |
|---|---|
| **Luau** | اللغة الأساسية. كل سكربتات NextM مكتوبة فيها تقريباً. ملفاتها \`.luau\`، وهي Lua مع زيادات |
| **HTML و CSS و JavaScript** | الواجهات والقوائم اللي تطلع فوق اللعبة |
| **Lua (سكربت FiveM)** | السكربت اللي فيه \`fxmanifest.lua\` يشتغل كثير منه. سكربتات ESX و QBCore ما تشتغل |
| **SQL** | قاعدة البيانات، جاهزة داخل السيرفر |

ما ينشغل: C#، و JavaScript على جهة السيرفر.

## تضيف سكربت

1. حط مجلد السكربت داخل \`resources\`.
2. من اللانشر: \`Host server\` ثم \`Save & restart\`. يشتغل لحاله مع السيرفر.
3. عدلت شيء؟ \`Save & restart\` مرة ثانية.
4. ما تبيه يشتغل؟ اكتب \`autostart = false\` في ملف \`resource.toml\` حقه. تشيل السطر يرجع يشتغل.

على السيرفر اللي له لوحة: \`refresh\` ثم \`start\` واسم المجلد، وبعد التعديل \`restart\` واسم المجلد، واللاعبين ما يطلعون. أو كلها من صفحة «السكربتات».

قبل ما تضيف سكربت من النت: اقراه أو خذه من أحد تثق فيه. السكربت يشتغل داخل سيرفرك.

## شكل السكربت

\`\`\`text
resources/
  hello/
    resource.toml
    server.luau      على السيرفر
    client.luau      في لعبة كل لاعب
\`\`\`

\`\`\`toml
description = "Says hello"
version = "1.0"
server_scripts = ["server.luau"]
client_scripts = ["client.luau"]
\`\`\`

\`server.luau\`:

\`\`\`lua
register_command("hello", function(source)
	local p = player(source)
	if not p then return end
	net.emit(source, "hello:welcome", "Welcome, " .. p.name)
end, { help = "Say hello" })
\`\`\`

\`client.luau\`:

\`\`\`lua
net.on("hello:welcome", function(text)
	ui.notify(text, 4000)
end)
\`\`\`

## السيرفر واللاعب

- اللي على السيرفر يقرر: الفلوس والأغراض والصلاحيات.
- اللي عند اللاعب يعرض بس، لأن اللاعب يقدر يعدله. لا تصدق رقم جاي منه، ولا تحط فيه كلمة سر.

## سكربت RP

فيه مكتبة جاهزة اسمها \`NextM\` تعطيك اللاعب وفلوسه ووظيفته وأغراضه. انسخ \`resources/nextm_core/sdk/nextm.luau\` في مجلدك وحطه أول ملف في القائمة.

\`\`\`lua
NextM.registerCommand("gift", { help = "Fifty for you", playersOnly = true }, function(ctx)
	if ctx.player:addMoney("cash", 50, "gift") then
		ctx.player:notify("Here you go.")
	end
end)
\`\`\`

الشرح خطوة خطوة: [اكتب سكربت](/docs/scripting). كل الوظائف: [السيرفر](/docs/core-server-functions)، [اللاعب](/docs/core-server-player)، [جهة اللاعب](/docs/core-client-functions).

## وظائف المنصة

تشتغل في أي سكربت، حتى بدون \`nextm_core\`. هذي أهمها.

| الوظيفة | وين | وش تسوي |
|---|---|---|
| \`register_command(name, fn, options)\` | الاثنين | أمر جديد. \`restricted = true\` للأدمن بس |
| \`on(name, fn)\`, \`emit(name, ...)\` | الاثنين | أحداث داخل نفس الجهة |
| \`net.emit(player, name, ...)\` | السيرفر | يرسل للاعب. \`-1\` للكل |
| \`net.emit(name, ...)\` | اللاعب | يرسل للسيرفر |
| \`net.on(name, fn)\` | الاثنين | يستقبل من الجهة الثانية |
| \`players()\`, \`player(id)\` | الاثنين | اللاعبين، أو واحد منهم |
| \`notice(id, text)\` | السيرفر | تنبيه للاعب |
| \`is_admin(id)\`, \`kick(id, reason)\` | السيرفر | هل هو أدمن، والطرد |
| \`spawn_car(id, model)\`, \`remove_object(object)\` | السيرفر | سيارة للاعب، وحذفها |
| \`prop.place(spec)\`, \`npc.create(spec)\` | السيرفر | مجسم أو شخص في العالم |
| \`target.add(spec)\` | السيرفر | خيار يطلع لما تناظر شيء |
| \`world.set_time("21:30")\`, \`world.set_weather("rain")\` | السيرفر | الوقت والطقس |
| \`store.get(key)\`, \`store.set(key, value)\` | الاثنين | حفظ بسيط |
| \`db.run(sql, values, fn)\` | السيرفر | قاعدة البيانات |
| \`http.request(options, fn)\` | السيرفر | طلب من موقع تسمح له في \`server.toml\` |
| \`provide(name, fn)\`, \`call(resource, name, ...)\` | الاثنين | وظيفة يستخدمها سكربت ثاني |
| \`ui.notify(text, ms)\` | اللاعب | تنبيه على شاشته |
| \`teleport.to(x, y, z)\` | اللاعب | ينقل اللاعب |
| \`anim.play(dictionary, clip)\`, \`anim.stop()\` | اللاعب | حركة على شخصيته |
| \`map.waypoint(x, y, z)\` | اللاعب | علامة على خريطته |
| \`set_timeout(ms, fn)\`, \`set_interval(ms, fn)\` | الاثنين | بعد وقت، أو كل وقت |

## ما اشتغل؟

| اللي تشوفه | الحل |
|---|---|
| السكربت ما اشتغل | آخر السطور في صفحة \`Host server\`، أو كونسول اللوحة، تكتب لك الملف والسطر |
| ما صار شيء داخل اللعبة | اضغط F9، أخطاء جهة اللاعب هناك |
| عدلت وما تغير | \`Save & restart\`، أو \`restart\` واسم السكربت في اللوحة |
| السيرفر ما شاف المجلد | \`refresh\` أول |
`, en: `# Languages, and adding a script

## Which language

| Language | What it is for |
|---|---|
| **Luau** | The main one. Nearly every NextM script is written in it. Its files end in \`.luau\`, and it is Lua with additions |
| **HTML, CSS and JavaScript** | Screens and menus over the game |
| **Lua (a FiveM script)** | Much of a script with an \`fxmanifest.lua\` works. Scripts for ESX and QBCore don't |
| **SQL** | The database, built into the server |

Not run: C#, and JavaScript on the server's side.

## Adding a script

1. Put the script's folder in \`resources\`.
2. In the launcher: \`Host server\`, then \`Save & restart\`. It starts with the server.
3. Changed something? \`Save & restart\` again.
4. Don't want it to run? Write \`autostart = false\` in its \`resource.toml\`. Take the line out and it runs again.

On a server with a panel: \`refresh\`, then \`start\` and the folder's name, and after a change \`restart\` and the folder's name, with the players still in. Or do it all on the Scripts page.

Before you add a script from the internet: read it, or take it from someone you trust. It runs inside your server.

## What a script looks like

\`\`\`text
resources/
  hello/
    resource.toml
    server.luau      on the server
    client.luau      in every player's game
\`\`\`

\`\`\`toml
description = "Says hello"
version = "1.0"
server_scripts = ["server.luau"]
client_scripts = ["client.luau"]
\`\`\`

\`server.luau\`:

\`\`\`lua
register_command("hello", function(source)
	local p = player(source)
	if not p then return end
	net.emit(source, "hello:welcome", "Welcome, " .. p.name)
end, { help = "Say hello" })
\`\`\`

\`client.luau\`:

\`\`\`lua
net.on("hello:welcome", function(text)
	ui.notify(text, 4000)
end)
\`\`\`

## The server and the player

- The server's side decides: money, items, rights.
- The player's side only shows things, because a player can change it. Never believe a number that comes from it, and never put a secret in it.

## A roleplay script

There is a library, \`NextM\`, that gives you the player, their money, job and items. Copy \`resources/nextm_core/sdk/nextm.luau\` into your folder and put it first in the list.

\`\`\`lua
NextM.registerCommand("gift", { help = "Fifty for you", playersOnly = true }, function(ctx)
	if ctx.player:addMoney("cash", 50, "gift") then
		ctx.player:notify("Here you go.")
	end
end)
\`\`\`

Step by step: [Writing a script](/docs/scripting). Every function: [server](/docs/core-server-functions), [player](/docs/core-server-player), [client](/docs/core-client-functions).

## The platform's functions

They work in any script, without \`nextm_core\` too. These are the main ones.

| Function | Where | What it does |
|---|---|---|
| \`register_command(name, fn, options)\` | Both | A new command. \`restricted = true\`: admins only |
| \`on(name, fn)\`, \`emit(name, ...)\` | Both | Events within one side |
| \`net.emit(player, name, ...)\` | Server | Sends to a player. \`-1\`: to all |
| \`net.emit(name, ...)\` | Client | Sends to the server |
| \`net.on(name, fn)\` | Both | Hears the other side |
| \`players()\`, \`player(id)\` | Both | The players, or one of them |
| \`notice(id, text)\` | Server | A notice to a player |
| \`is_admin(id)\`, \`kick(id, reason)\` | Server | Whether they are an admin, and removing them |
| \`spawn_car(id, model)\`, \`remove_object(object)\` | Server | A car for a player, and taking it away |
| \`prop.place(spec)\`, \`npc.create(spec)\` | Server | An object or a person in the world |
| \`target.add(spec)\` | Server | A choice that shows when one looks at something |
| \`world.set_time("21:30")\`, \`world.set_weather("rain")\` | Server | Time and weather |
| \`store.get(key)\`, \`store.set(key, value)\` | Both | Simple saving |
| \`db.run(sql, values, fn)\` | Server | The database |
| \`http.request(options, fn)\` | Server | Asks a site that \`server.toml\` allows |
| \`provide(name, fn)\`, \`call(resource, name, ...)\` | Both | A function other scripts can use |
| \`ui.notify(text, ms)\` | Client | A notice on their screen |
| \`teleport.to(x, y, z)\` | Client | Moves the player |
| \`anim.play(dictionary, clip)\`, \`anim.stop()\` | Client | An animation on their character |
| \`map.waypoint(x, y, z)\` | Client | A marker on their map |
| \`set_timeout(ms, fn)\`, \`set_interval(ms, fn)\` | Both | After a time, or every so often |

## It doesn't work

| What you see | What to do |
|---|---|
| The script doesn't start | The last lines on \`Host server\`, or the panel's console, name the file and the line |
| Nothing happens in the game | Press F9: errors of the player's side are there |
| You changed it and nothing changed | \`Save & restart\`, or \`restart\` and the script's name on the panel |
| The server doesn't see the folder | \`refresh\` first |
` },
};
