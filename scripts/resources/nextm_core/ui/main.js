/* XEL framework (https://github.com/xel-framework/xel). Copyright (c) the XEL authors. LGPL-3.0-or-later: see LICENSE. */
// The page's core: strings, theme, the link to the Luau side, input routing, and the small things
// that sit over the game (HUD, notifications, prompt, progress, death). The big screens have their
// own files.
// The contract is docs/dev/contracts.md, section 6.
'use strict';

// Every string the page shows. `init.locale` replaces them by key; {words} are filled in here.
const DEFAULT_STRINGS = {
  "locale_code": "en-US",
  "dob_order": "mdy",

  "unit_g": "{n} g",
  "unit_kg": "{n} kg",

  "key_accept": "Enter",
  "key_back": "Esc",
  "key_erase": "⌫",
  "key_erase_long": "Backspace",
  "key_secondary": "Space",
  "key_use": "U",
  "key_split": "S",
  "key_give": "G",
  "key_send": "T",
  "key_destroy": "Del",
  "key_drop": "D",

  "hud_cash": "Cash",
  "hud_bank": "Bank",
  "hud_dirty": "Marked cash",
  "hud_society": "Company money",
  "inventory_drawn": "Out",
  "inventory_tab_all": "All",
  "inventory_tab_food": "Food",
  "inventory_tab_care": "Medical",
  "inventory_tab_weapon": "Weapons",
  "inventory_tab_gear": "Tools",
  "inventory_tab_other": "Other",
  "inventory_none": "Nothing of this kind here.",
  "hud_off_duty": "Off duty",
  "hud_id": "ID {id}",
  "hud_health": "Health",
  "hud_hunger": "Hunger",
  "hud_thirst": "Thirst",
    "hud_health": "Health",
    "hud_stamina": "Stamina",
    "hud_armour": "Armour",
  "hud_height": "Altitude",
  "hud_voice": "Voice",
  "hud_speed": "Speed",
  "hud_gear": "Gear",
  "hud_fuel": "Fuel: {n}%",
  "way_0": "N|North",
  "way_1": "NE|North-east",
  "way_2": "E|East",
  "way_3": "SE|South-east",
  "way_4": "S|South",
  "way_5": "SW|South-west",
  "way_6": "W|West",
  "way_7": "NW|North-west",
  "quick_on": "On",
  "quick_off": "Off",
  "quick_list_main": "Quick access",
  "quick_list_vehicle": "Vehicle",
  "quick_list_doors": "Doors",
  "quick_list_seats": "Seats",
  "quick_list_people": "Someone close by",
  "quick_list_voice": "Voice range",
  "quick_vehicle": "Vehicle",
  "quick_emotes": "Gestures and dances",
  "quick_people": "Drag or carry",
  "quick_voice": "Voice range",
  "quick_bag": "Inventory",
  "quick_card": "ID card",
  "quick_keys": "Vehicle keys",
  "quick_phone": "Phone",
  "quick_radio": "Radio",
  "quick_free": "Get free",
  "quick_engine": "Engine",
  "quick_lights": "Headlights",
  "quick_beams": "High beams",
  "quick_hazard": "Hazard lights",
  "quick_left": "Left indicator",
  "quick_right": "Right indicator",
  "quick_doors": "Doors",
  "quick_hood": "Hood",
  "quick_boot": "Trunk",
  "quick_all_doors": "All doors",
  "quick_open": "Open",
  "quick_closed": "Closed",
  "quick_group_body": "Body",
  "quick_group_doors": "Doors",
  "quick_group_lights": "Lights",
  "quick_group_seats": "Seats",
  "quick_group_other": "Auxiliary",
  "quick_move": "Move",
  "quick_glovebox": "Glovebox",
  "quick_seats": "Seats",
  "quick_open_all": "Open all",
  "quick_close_all": "Close all",
  "quick_lamps": "Lights",
  "quick_list_lamps": "Lights",
  "quick_back": "Back",
  "quick_shut": "Close",
    "quick_menu": "Menu",
    "quick_take": "Select",
  "quick_front_left": "Front left",
  "quick_front_right": "Front right",
  "quick_rear_left": "Rear left",
  "quick_rear_right": "Rear right",
  "quick_seat_driver": "Driver",
  "quick_seat_front": "Front passenger",
  "quick_seat_left": "Rear left seat",
  "quick_seat_right": "Rear right seat",
  "quick_get_out": "Get out",
  "quick_drag": "Drag",
  "quick_carry": "Carry",
  "quick_take_out": "Take out of the vehicle",
  "quick_release": "Let go",
  "quick_put_in": "Put in the vehicle",
  "quick_whisper": "Whisper",
  "quick_normal": "Normal",
  "quick_shout": "Shout",

  "progress_cancel": "Cancel",

  "death_title": "You are down",
  "death_wait": "Another player can still revive you.",
  "death_ready": "Wait for help, or go to the hospital.",
  "death_timer": "Time left",
  "death_respawn": "Go to the hospital",
  "death_respawn_fee": "Go to the hospital for {fee}",

  "characters_title": "Select character",
  "characters_count": "{used} of {max}",
  "characters_new": "New character",
  "characters_play": "Play",
  "characters_choose": "Select character",
  "characters_loading": "Loading {name}",
  "characters_wait": "You can play again in {seconds} s",
  "characters_look": "Getting your character ready",
  "characters_look_wait": "Getting your character ready: {seconds} s",
  "characters_delete": "Delete",
  "characters_look_change": "Change look",
  "characters_delete_title": "Delete {name}?",
  "characters_delete_text": "Money, items and job go too. This can't be undone.",
  "characters_delete_confirm": "Delete",
  "characters_delete_keep": "Keep",
  "characters_deleting": "Deleting {name}",
  "characters_last_played": "Last played",
  "characters_never_played": "Never",

  "character_id": "Citizen ID",
  "character_firstname": "First name",
  "character_lastname": "Last name",
  "character_dob": "Date of birth",
  "character_sex": "Sex",
  "character_nationality": "Nationality",
  "character_look": "Style",
  "character_way": "Look",
  "look_own": "Make my own",
  "look_ready": "Ready-made",
  "look_own_hint": "Face, hair, body and clothes: you choose them right after.",
  "character_outfit": "Person",
  "outfit_n": "Person {n}",
  "outfit_picking": "Finding someone…",
  "outfit_none": "—",
  "outfit_random": "Another person",
  "person_coming": "Loading character…",
    "loading_city": "Entering the city…",
  "world_loading": "Entering the city…",
  "sex_m": "Male",
  "sex_f": "Female",
  "dob_day": "Day",
  "dob_month": "Month",
  "dob_year": "Year",

  "create_title": "New character",
  "sel_create": "Create",
  "char_begin": "Begin story",
  "body_title": "Body selection",
  "identity_title": "Identity creation",
  "identity_about": "Enter your character's identity details in order to proceed.",
  "ph_firstname": "Enter first name",
  "ph_lastname": "Enter last name",
  "ph_nationality": "Enter nationality",
  "ph_dob": "Choose a date",
  "create_confirm": "Confirm",
  "create_cancel": "Cancel",
  "delete_type": "Type the character name to confirm",
  "hint_move": "Move",
  "hint_select": "Select",
  "create_submit": "Create character",
  "create_busy": "Creating character",
  "create_back": "Back",
  "create_need_firstname": "Enter a first name.",
  "create_need_lastname": "Enter a last name.",
  "create_need_dob": "Choose a date of birth.",
  "create_need_nationality": "Enter a nationality.",

  "inventory_title": "Inventory",
  "inventory_weight": "{used} of {max}",
  "inventory_pick": "Right-click an item to see what you can do with it.",
  "inventory_slot_empty": "Empty slot",
  "inventory_count": "Amount",
  "inventory_use": "Use",
  "inventory_stow": "Put away",
  "inventory_put_away": "Put away",
  "inventory_move": "Move",
  "inventory_place": "Put down",
  "inventory_moving": "Choose a slot for {label}.",
  "inventory_put_in": "Put in {label}",
  "inventory_take": "Take",
  "inventory_split": "Split",
  "inventory_split_do": "Split off {n}",
  "inventory_put_in_n": "Put {n} in {label}",
  "inventory_take_n": "Take {n}",
  "inventory_give": "Give",
  "inventory_give_to": "Give {n} to",
  "inventory_give_nobody": "Nobody is close enough. Stand next to the player and try again.",
  "inventory_drop": "Drop",
  "inventory_drop_do": "Drop {n}",
  "inventory_drop_text": "It stays on the ground, for anyone to pick up.",
  "inventory_destroy": "Destroy",
  "inventory_destroy_text": "Destroyed items are gone for good.",
  "inventory_destroy_do": "Destroy {n}",
  "inventory_back": "Back",
  "inventory_all": "All",
  "inventory_less": "One less",
  "inventory_more": "One more",
  "kind_food": "Food",
  "kind_drink": "Drink",
  "kind_care": "Care",
  "kind_weapon": "Weapon",
  "kind_gear": "Gear",
  "kind_other": "Other",
  "meta_name": "Name",
  "meta_dob": "Date of birth",
  "meta_citizenid": "Citizen ID",
  "meta_serial": "Serial number",
  "meta_plate": "Plate",
  "meta_purity": "Purity (%)",
  "meta_effects": "Effects",
  "inventory_close": "Close",
  "inventory_no_room": "There is no free slot in {label}.",

  "edit_title": "Your screen",
  "edit_help": "Drag a piece to move it, its corner to size it.",
  "edit_help_keys": "Space goes to the piece and back. There the arrows move it, Page Up and Page Down size it.",
  "edit_open": "Arrange your screen",
  "edit_tab_inventory": "Inventory",
  "edit_tab_hud": "HUD",
  "edit_tab_map": "Map",
  "map_help": "Choose what you want to see. Only your own map changes.",
  "map_here": "On this server",
  "map_off": "Off",
  "map_on": "On",
  "map_always": "Always",
  "map_always_help": "On: you see one when you come close. Always: all of them stay at the edge of the small map, however far away.",
  "map_nearest": "Keep the nearest of each kind at the edge too",
  "map_all": "Show all",
  "map_none": "Hide all",
  "edit_layout": "Layout",
  "edit_layout_stacked": "Stacked",
  "edit_layout_belt": "Belt",
  "edit_layout_sides": "Sides",
  "edit_pockets": "Pockets",
  "edit_container": "Trunk or stash",
  "edit_card": "Chosen item",
  "edit_status": "Status bars",
  "edit_money": "Money and job",
  "edit_drive": "Speedometer",
  "edit_prompt": "Button prompt",
  "edit_notes": "Notifications",
  "edit_news": "Items you get",
  "edit_show": "Show",
  "edit_show_auto": "When needed",
  "edit_show_always": "Always",
  "edit_show_never": "Never",
  "edit_show_yes": "Yes",
  "edit_previous": "Previous piece",
  "edit_next": "Next piece",
  "edit_size": "Size",
  "edit_solid": "Opacity",
  "edit_look": "Look",
  "edit_bars": "Bars",
  "edit_rings": "Rings",
  "edit_dial": "Dial",
  "edit_way": "Direction",
  "edit_down": "Down",
  "edit_across": "Across",
  "edit_unit": "Unit",
  "edit_health": "Health too. The game shows its own as well when you are hurt",
  "edit_reset": "Reset",
  "edit_cancel": "Cancel",
  "edit_done": "Done",
  "edit_sample_note": "A message looks like this.",
  "edit_sample_prompt": "Open the trunk",
  "edit_sample_item": "Item",
  "menu_select": "Select",
  "menu_back": "Back",
  "menu_close": "Close",
  "menu_position": "{n} of {max}",
  "menu_empty": "Nothing to choose here.",

  "dialog_confirm": "Confirm",
  "dialog_cancel": "Cancel",
  "dialog_yes": "Yes",
  "dialog_no": "No",
  "dialog_choose": "Choose one",
  "dialog_required": "Fill this in.",
  "dialog_required_choice": "Pick an option to continue.",
  "dialog_required_check": "Tick this to continue.",
  "dialog_not_number": "Enter a number.",
  "dialog_min": "Enter {min} or more.",
  "dialog_max": "Enter {max} or less.",
  "dialog_min_length": "Use at least {min} characters.",
  "dialog_max_length": "Use {max} characters or fewer.",

  "error_generic": "That didn't work. Try again.",
  "error_no_answer": "The server didn't answer. Try again."
};

// The skin a server gets without choosing one in `theme.style`: "game" or "glass".
const DEFAULT_STYLE = 'game';

const UI = (() => {
  let strings = { ...DEFAULT_STRINGS };
  let currency = '$';
  let keys = { inventory: '', interact: '', hud: '', cancel: '' };

  // ---------------------------------------------------------------- values from Luau

  // Luau can't tell an empty list from an empty table: anything that isn't an array is an empty list.
  const list = (value) => (Array.isArray(value) ? value.filter((v) => v !== null && v !== undefined) : []);
  const number = (value, fallback = 0) => {
    const n = value === null || (typeof value === 'string' && value.trim() === '') ? NaN : Number(value);
    return Number.isFinite(n) ? n : fallback;
  };
  const text = (value) => {
    if (value === null || value === undefined) return '';
    return typeof value === 'object' ? text(value.label ?? value.name) : String(value);
  };

  // ---------------------------------------------------------------- strings

  function t(key, vars) {
    const raw = strings[key] ?? key;
    return vars ? raw.replace(/\{(\w+)\}/g, (all, name) => (Object.hasOwn(vars, name) ? String(vars[name]) : all)) : raw;
  }
  const has = (key) => Object.hasOwn(strings, key);

  function format(make) {
    try { return make(t('locale_code')); } catch { return make('en-US'); }
  }
  const count = (n) => format((code) => new Intl.NumberFormat(code, { maximumFractionDigits: 2 }).format(n));
  // Written as the game writes it in every language, and as NextM.money does on the server: $334,580.
  const money = (n) => (n < 0 ? '-' : '') + currency + new Intl.NumberFormat('en-US').format(Math.abs(Math.round(n)));
  const weight = (grams) => (Math.abs(grams) < 1000
    ? t('unit_g', { n: count(Math.round(grams)) })
    : t('unit_kg', { n: count(Math.round(grams / 10) / 100) }));

  // A date as YYYY-MM-DD, an ISO date and time, or Unix time in seconds or milliseconds.
  function date(value) {
    if (value === null || value === undefined || value === '') return '';
    const plain = /^(\d{4})-(\d\d)-(\d\d)$/.exec(String(value));
    let day;
    if (plain) day = new Date(+plain[1], +plain[2] - 1, +plain[3]);
    else if (Number.isFinite(Number(value))) day = new Date(Number(value) * (Number(value) > 1e11 ? 1 : 1000));
    else day = new Date(String(value).replace(' ', 'T'));
    if (Number.isNaN(day.getTime())) return text(value);
    return format((code) => new Intl.DateTimeFormat(code, { year: 'numeric', month: '2-digit', day: '2-digit' }).format(day));
  }

  // ---------------------------------------------------------------- theme

  // `init.theme` may set style, accent, surface, text, glass, radius, font, displayFont, logo and name.
  // What it leaves out comes from main.css, where each skin has its own defaults. Every value is checked; one that fails is
  // left out. The colours that have to stay readable on others are worked out here, by WCAG contrast.
  const HEX = /^#[0-9a-f]{6}$/i;
  const rgb = (hex) => [1, 3, 5].map((i) => parseInt(hex.slice(i, i + 2), 16));
  const css = (color) => `rgb(${color.map(Math.round).join(' ')})`;
  const mix = (a, b, share) => a.map((v, i) => v + (b[i] - v) * share);
  const BLACK = [0, 0, 0];
  const WHITE = [255, 255, 255];

  function contrast(a, b) {
    const [x, y] = [a, b].map((color) => {
      const [r, g, bl] = color.map((v) => (v / 255 <= 0.04045 ? v / 255 / 12.92 : ((v / 255 + 0.055) / 1.055) ** 2.4));
      return 0.2126 * r + 0.7152 * g + 0.0722 * bl + 0.05;
    });
    return Math.max(x, y) / Math.min(x, y);
  }

  // The colour itself when it reads on the surface, else the closest mix with the text that does.
  function inkOn(surface, ink, color) {
    for (let share = 0; share < 1; share += 0.05) {
      const tried = mix(color, ink, share);
      if (contrast(tried, surface) >= 4.5) return tried;
    }
    return ink;
  }

  // A file inside the page's folder, such as fonts/mine.woff2. Anything else is no file.
  function ownFile(value, kinds) {
    const path = text(value);
    return new RegExp(`^[\\w-][\\w.-]*(/[\\w-][\\w.-]*)*\\.(${kinds})$`, 'i').test(path) && !path.includes('..') ? path : '';
  }

  let brand = { logo: '', name: '' };
  let displayFont = null;

  function applyTheme(given) {
    const theme = given && typeof given === 'object' ? given : {};
    const root = document.documentElement;
    root.removeAttribute('style');
    root.dataset.style = ['game', 'glass'].includes(theme.style) ? theme.style : DEFAULT_STYLE;
    const sheet = getComputedStyle(root);
    const own = (name) => sheet.getPropertyValue(`--${name}`).trim();
    const pick = (name) => [theme[name], own(name), '#808080'].find((v) => HEX.test(v));
    const set = (name, value) => root.style.setProperty(`--${name}`, value);
    const within = (value, low, high) => typeof value === 'number' && value >= low && value <= high;

    const glass = within(theme.glass, 0, 1) ? theme.glass : number(own('glass'), 0.72);
    const surface = rgb(pick('surface'));
    const dark = contrast(WHITE, surface) >= contrast(BLACK, surface);
    // Through glass the game shows: judge colours on the surface as a fairly bright (or dark) view leaves it.
    const behind = root.dataset.style === 'glass' ? mix(surface, dark ? WHITE : BLACK, (1 - glass) * 0.6) : surface;
    let ink = rgb(pick('text'));
    if (contrast(ink, behind) < 4.5) ink = dark ? WHITE : mix(BLACK, surface, 0.12); // also when only the surface was given
    const accent = rgb(pick('accent'));
    const deep = dark ? mix(surface, accent, 0.1) : ink; // a dark of the same family, for text on the accent
    const textOn = (color) => (contrast(WHITE, color) >= contrast(deep, color) ? WHITE : deep);

    root.dataset.tone = dark ? 'dark' : 'light';
    root.style.colorScheme = root.dataset.tone;
    set('glass', glass);
    set('surface', css(surface));
    set('text', css(ink));
    set('accent', css(accent));
    set('on-accent', css(textOn(accent)));
    set('accent-ink', css(inkOn(behind, ink, accent)));
    for (const name of ['danger', 'warning', 'success']) {
      const color = rgb(pick(name));
      set(`${name}-ink`, css(inkOn(behind, ink, color)));
      if (name === 'danger') set('on-danger', css(textOn(color)));
    }

    if (within(theme.radius, 0, 40)) set('radius', `${theme.radius / 16}rem`); // pixels at 1080p; grows with the page
    if (typeof theme.font === 'string' && /^[\p{L}\p{N} ,'"_-]{1,200}$/u.test(theme.font)) set('font', `${theme.font}, ${own('font')}`);
    useDisplayFont(ownFile(theme.displayFont, 'woff2?|ttf|otf'), own('display'));
    brand = { logo: ownFile(theme.logo, 'png|jpe?g|webp|gif|svg'), name: text(theme.name).trim().slice(0, 60) };
  }

  // The server's own font for money. It is set at its own width: the squeeze is made for the one we ship.
  function useDisplayFont(path, fallback) {
    if (displayFont) document.fonts.delete(displayFont);
    displayFont = null;
    if (!path) return;
    const face = new FontFace('Server display', `url("${path}")`);
    displayFont = face;
    face.load().then(() => {
      if (displayFont !== face) return;
      document.fonts.add(face);
      document.documentElement.style.setProperty('--display', `"Server display", ${fallback}`);
      document.documentElement.style.setProperty('--squeeze', '1');
    }).catch(() => console.warn(`theme.displayFont: ${path} can't be loaded`));
  }

  // ---------------------------------------------------------------- elements

  // h('button', {class, onclick, disabled, 'aria-label'}, children...). Strings become text nodes.
  function h(tag, props = {}, ...children) {
    const el = document.createElement(tag);
    if (tag === 'button') el.type = 'button';
    for (const [key, value] of Object.entries(props)) {
      if (value === undefined || value === null || value === false) continue;
      if (key.startsWith('on')) el.addEventListener(key.slice(2), value);
      else if (key === 'class') el.className = value;
      else if (key === 'value') el.value = value;
      else el.setAttribute(key, value === true ? '' : String(value));
    }
    el.append(...children.flat().filter((c) => c !== null && c !== undefined && c !== false)
      .map((c) => (c instanceof Node ? c : String(c))));
    return el;
  }

  // A key cap that follows the input in use: the keyboard's name, or the controller's letter. With the
  // mouse it is gone, and the icon right after it shows instead.
  const PAD = { accept: 'A', back: 'B', erase: 'B', secondary: 'X', use: 'Y' };
  const cap = (action, key) => h('span', { class: PAD[action] ? 'cap' : 'cap no-pad', 'aria-hidden': 'true' },
    h('kbd', { class: 'on-keys' }, key || t(`key_${action}`)),
    PAD[action] ? h('kbd', { class: 'on-pad' }, PAD[action]) : null);
  // Items with a picture of their own, ui/items/<name>.webp: a new one goes here and in resource.toml. They come
  // from SwisserDev's icons (github.com/SwisserDev/fivem-inventory-icons, CC0, and ai.swisser.dev).
  const PHOTOS = new Set(`
    armour bandage bat binoculars bread burger coffee coke cola crowbar defib evidencebag
    fish fishingrod flashbang flashlight goldwatch golfclub grenade grouper handcuffs idcard jerrycan knife
    lighter lockpick machete medkit molotov orange parcel phone pistol pistol_ammo radio repairkit rifle rifle_ammo
    rope sandwich sardine scrap sledgehammer snapper stickybomb tarpon water weed
    ammo_smg ammo_shotgun ammo_mg ammo_sniper duffelbag weed_seed weed_bud meth ecstasy goldbar pickaxe ironbar copperbar gold_ore gemstone
  `.trim().split(/\s+/));
  // Items that show the picture of another, or one of their kind.
  const SHARED = {
    pistol_es18: 'gun_heavypistol', pistol_k17: 'gun_combatpistol', pistol_k17auto: 'gun_appistol',
    pistol_1922: 'gun_vintage', pistol_drx: 'gun_ceramic', pistol_nipper: 'gun_sns',
    pistol_kalinga: 'gun_pistol50', revolver_38: 'gun_doubleaction', revolver_wcr1: 'gun_doubleaction',
    revolver_mustang: 'gun_revolver', revolver_akulus: 'gun_revolver', revolver_morgan: 'gun_navy',
    smg_w10: 'gun_microsmg', smg_type9: 'gun_microsmg', smg_vf5: 'gun_smg', smg_dsg: 'gun_smg',
    smg_vf5c: 'gun_minismg', smg_vatra: 'gun_minismg', smg_dw9: 'gun_tecpistol', smg_pd90: 'gun_assaultsmg',
    rifle_kz59: 'gun_ak', rifle_hind: 'gun_ak', rifle_556: 'gun_carbine', rifle_w22: 'gun_carbine',
    rifle_heathen: 'gun_special', rifle_fra: 'gun_battle', rifle_w14: 'gun_battle', rifle_vfg1: 'gun_bullpup',
    rifle_mediator: 'gun_tactical', rifle_m306: 'gun_heavyrifle', rifle_m306tmr: 'gun_heavyrifle',
    shotgun_moreland: 'gun_pump', shotgun_longshot: 'gun_pump', shotgun_super400: 'gun_pump',
    shotgun_gorse: 'gun_dbshotgun', shotgun_hobo: 'gun_dbshotgun', shotgun_shortstraw: 'gun_sawnoff',
    shotgun_drifter: 'gun_sawnoff', shotgun_az1200: 'gun_combatshotgun', shotgun_verro: 'gun_combatshotgun',
    shotgun_comshot: 'gun_autoshotgun', shotgun_kvga12: 'gun_autoshotgun', sniper_sm69: 'gun_sniper',
    sniper_sms01: 'gun_sniper', sniper_ffsr: 'gun_heavysniper', sniper_ff50: 'gun_heavysniper',
    machinegun_m350: 'gun_mg', machinegun_lmg6: 'gun_combatmg', launcher_boomer: 'gun_glauncher',
    launcher_glr40: 'gun_glauncher', stungun_shocker: 'gun_stun', grow_fertiliser: 'weed_nutrition',
    coca_paste: 'coke_brick', chem_solvent: 'acetone', markedbills: 'cash_stack', robbery_jewels: 'jewels',
    robbery_goldbar: 'goldbar', casinochip: 'chips', ammo_pistol: 'pistol_ammo', ammo_revolver: 'pistol_ammo',
    ammo_rifle: 'rifle_ammo', ammo_tactical: 'rifle_ammo', ammo_smallgame: 'rifle_ammo', phone_pro: 'phone',
    phone_classic: 'phone', phone_edge: 'phone', phone_slim: 'phone', phone_blue: 'phone', grow_water: 'water',
  };
  // The picture of an item: its own, or else the game skin has drawings and the other one the glyph. `name` is an
  // item's, or one of the pictures' own.
  function picture(name) {
    const file = PHOTOS.has(name) ? name : Object.hasOwn(SHARED, name) ? SHARED[name] : null;
    if (!file) return drawing(name);
    const img = h('img', { class: 'icon photo', src: `items/${file}.webp`, alt: '', draggable: 'false', decoding: 'sync' });
    img.addEventListener('error', () => img.replaceWith(drawing(name)), { once: true });
    return img;
  }
  function drawing(name) {
    const known = Object.hasOwn(ICONS, name);
    const drawn = Object.hasOwn(ART, name) ? name : known ? '' : itemArt(name);
    if (drawn && document.documentElement.dataset.style === 'game') return art(drawn);
    return icon(known ? name : itemIcon(name));
  }
  const hint = (action, label) => h('span', { class: 'hint' }, cap(action), label);

  // ---------------------------------------------------------------- the Luau side

  async function post(route, body = {}) {
    try {
      const response = await fetch(`/${route}`, {
        method: 'POST', headers: { 'Content-Type': 'application/json' }, body: JSON.stringify(body),
      });
      const answer = await response.json();
      return { ok: answer?.ok !== false, error: answer?.error };
    } catch {
      return { ok: false, error: 'no_answer' };
    }
  }

  // `error` is a short code with a string of its own, or already a sentence.
  function errorText(error) {
    const code = text(error);
    if (has(`error_${code}`)) return t(`error_${code}`);
    return /\s/.test(code) ? code : t('error_generic');
  }

  const handlers = {};
  const onInit = [];

  // The page's own files against their sizes in this version of NextM (files.luau), once a visit: one missing or
  // shorter, as a hosting panel that stops uploads at a size leaves it, is told back to be named in the
  // server's console. A copy with CRLF line ends is only bigger, so it isn't one.
  handlers.files = async ({ files }) => {
    if (!files || typeof files !== 'object') return;
    const bad = [];
    for (const [file, size] of Object.entries(files)) {
      if (!/^ui\/[\w./-]+$/.test(file) || file.includes('..')) continue;
      let got = -1;
      try {
        const response = await fetch(`/${file}`);
        if (response.ok) got = (await response.arrayBuffer()).byteLength;
      } catch {}
      if (got < size) bad.push({ file, size: got });
    }
    if (bad.length) post('files', { bad });
  };

  // ---------------------------------------------------------------- layers and input

  // The open layer with the highest z gets the keys; the ones below it are inert.
  const layers = [];
  let front = null;

  // `steps`: it tells one step back from closing (a menu). For the others Escape is simply the way back.
  function layer(el, z, { key, letter, focus: land, steps = false }) {
    const self = { el, z, key, letter, land, steps, open: false };
    layers.push(self);
    layers.sort((a, b) => a.z - b.z);
    self.show = () => { el.hidden = false; self.open = true; refresh(); };
    self.hide = () => { el.hidden = true; self.open = false; refresh(); };
    return self;
  }

  function refresh() {
    const next = layers.findLast((l) => l.open) ?? null;
    for (const l of layers) l.el.inert = l.open && l !== next;
    if (next === front) return;
    front = next;
    wanted = null;
    if (front) front.land?.();
    else document.activeElement?.blur?.();
    insist();
  }

  // A screen opens on its first field, so the player can type at once. But the platform may give this page
  // the keyboard only after it has opened, when asking for the focus did nothing yet, and may drop the focus
  // on the body just after we got it. So the page remembers where the focus belongs and puts it back: a few
  // times after a screen opens, when the window gets the focus, and when it falls on nothing. What the player
  // chose since is where it belongs, and nothing happens while no screen is open.
  const AGAIN = [30, 80, 200, 500, 1000];
  let wanted = null;
  let insisting = [];
  let returned = []; // when it was last put back: two sides pulling at it must not go on for ever
  const visited = new WeakSet(); // fields that had the focus, and so a caret to keep

  function insist() {
    for (const timer of insisting) clearTimeout(timer);
    insisting = front ? AGAIN.map((ms) => setTimeout(giveBack, ms)) : [];
  }

  function giveBack() {
    const active = document.activeElement;
    // Never window.focus() here: the page would say it has the keyboard without having it, and leave the keys
    // that the Luau side hands over.
    if (!front || (active && active !== document.body)) return;
    const now = performance.now();
    returned = returned.filter((at) => now - at < 1000);
    if (returned.length >= 12) return;
    returned.push(now);
    const el = wanted;
    if (!el?.isConnected || !front.el.contains(el) || !isUsable(el)) { front.land?.(); return; }
    const caret = isTyping(el) && visited.has(el) ? [el.selectionStart, el.selectionEnd] : null;
    el.focus({ preventScroll: true });
    if (caret) el.setSelectionRange(...caret);
  }

  document.addEventListener('focusin', ({ target }) => {
    if (!front?.el.contains(target)) return;
    wanted = target;
    visited.add(target);
  });
  // Nothing took it over: look again once whatever moved it is done.
  document.addEventListener('focusout', ({ relatedTarget }) => { if (front && !relatedTarget) setTimeout(giveBack, 0); });
  window.addEventListener('focus', () => { if (front) { giveBack(); insist(); } });

  function setInput(mode) {
    if (document.documentElement.dataset.input !== mode) document.documentElement.dataset.input = mode;
  }

  const isKey = (pressed, name) => !!text(keys[name]) && pressed.toLowerCase() === text(keys[name]).toLowerCase();
  const isTyping = (el) => !!el?.matches?.('input, textarea');
  const isUsable = (el) => !el.disabled && !el.closest('[inert], [hidden]') && el.getClientRects().length > 0;
  const stops = (root) => [...root.querySelectorAll('button, input, [tabindex="0"]')]
    .filter((el) => el.tabIndex >= 0 && isUsable(el));

  function focus(el) {
    if (!el) return false;
    if (front?.el.contains(el)) wanted = el;
    el.focus({ preventScroll: true });
    el.scrollIntoView({ block: 'nearest', inline: 'nearest' });
    return true;
  }

  // Moves the focus to the closest control that lies in that direction, if there is one. What sits straight ahead
  // wins over what is merely close: sideways distance costs three times as much. Between two that are
  // equally near, the one that starts on the same line wins, so a form leads to its main button.
  function step(root, direction) {
    const all = stops(root);
    const from = document.activeElement;
    if (!all.includes(from)) return focus(all[0]);
    const vertical = direction === 'up' || direction === 'down';
    const forward = direction === 'down' || direction === 'right';
    const span = (el) => {
      const r = el.getBoundingClientRect();
      return vertical ? { a: r.top, b: r.bottom, c: r.left, d: r.right } : { a: r.left, b: r.right, c: r.top, d: r.bottom };
    };
    const here = span(from);
    let best = null;
    let bestCost = Infinity;
    for (const el of all) {
      if (el === from) continue;
      const there = span(el);
      const ahead = forward ? there.a - here.b : here.a - there.b;
      if (ahead < -2) continue;
      const aside = Math.max(0, there.c - here.d, here.c - there.d);
      const cost = ahead + aside * 3 + Math.abs(there.c - here.c) * 0.1;
      if (cost < bestCost) { best = el; bestCost = cost; }
    }
    return focus(best);
  }

  // One action from any device. True when something took it.
  function act(action) {
    if (!front) return false;
    if (!front.steps) {
      if (action === 'erase') return false;
      if (action === 'escape') action = 'back';
    }
    const active = document.activeElement;
    const el = active !== front.el && front.el.contains(active) ? active : null;
    if (action === 'accept' && isTyping(el) && document.documentElement.dataset.input === 'pad'
      && window.SixMPad?.openKeyboard) {
      window.SixMPad.openKeyboard(el);
      return true;
    }
    if (el?.onAct?.(action)) return true;
    if (front.key?.(action, el)) return true;
    if (action === 'accept') {
      if (!el) focus(stops(front.el)[0]);
      else if (!isTyping(el)) el.click();
      return true;
    }
    if (['up', 'down', 'left', 'right'].includes(action)) { step(front.el, action); return true; }
    return false;
  }

  const KEYS = {
    ArrowUp: 'up', ArrowDown: 'down', ArrowLeft: 'left', ArrowRight: 'right', Enter: 'accept', Escape: 'escape', Backspace: 'erase',
    ' ': 'secondary', PageUp: 'page_up', PageDown: 'page_down', Home: 'home', End: 'end', Delete: 'delete',
  };
  const ONCE = ['accept', 'back', 'escape', 'erase', 'secondary', 'tertiary', 'delete'];
  const TEXT_KEYS = ['ArrowLeft', 'ArrowRight', ' ', 'Home', 'End', 'Delete', 'Backspace'];

  // The key that opened a screen may still be down when we get the keyboard: its repeats are not for us, or
  // they would be typed in the first field.
  const held = new Set();
  window.addEventListener('keydown', (e) => {
    if (!e.repeat) held.add(e.code);
    else if (!held.has(e.code)) { e.preventDefault(); e.stopImmediatePropagation(); }
  }, true);
  window.addEventListener('keyup', (e) => held.delete(e.code), true);
  window.addEventListener('blur', () => held.clear());

  window.addEventListener('keydown', (e) => {
    if (e.defaultPrevented || e.isComposing || e.ctrlKey || e.altKey || e.metaKey) return;
    setInput('keys');
    const el = document.activeElement;
    const typing = isTyping(el);
    const action = Object.hasOwn(KEYS, e.key) ? KEYS[e.key] : null;
    if (!action || (typing && TEXT_KEYS.includes(e.key))) {
      // A field made for one small number turns left and right into steps.
      if (action && el.onAct?.(action)) e.preventDefault();
      else if (!action && (!typing || e.key.length > 1) && !e.repeat && (isKey(e.key, 'cancel') && cancelProgress() || front?.letter?.(e.key))) e.preventDefault();
      return;
    }
    if (e.repeat && ONCE.includes(action)) { e.preventDefault(); return; }
    if (act(action)) e.preventDefault();
  });
  for (const type of ['pointerdown', 'wheel']) {
    window.addEventListener(type, () => setInput('mouse'), { capture: true, passive: true });
  }

  // Keys the Luau side read for us. Only when the page has no keyboard of its own: else they come twice.
  // `free`: a menu the player walks about with. The page was never given the keyboard, whatever it believes.
  const HANDED = {
    left: 'left', right: 'right', up: 'up', down: 'down', home: 'home', end: 'end', delete: 'delete', tab: 'down',
    page_up: 'page_up', page_down: 'page_down', accept: 'accept', back: 'back', close: 'escape',
  };
  function write(el, put, back) {
    let [from, to] = [el.selectionStart ?? el.value.length, el.selectionEnd ?? el.value.length];
    if (back && from === to) from = Math.max(0, from - 1);
    if (put && el.maxLength >= 0 && el.value.length - (to - from) + put.length > el.maxLength) return;
    el.setRangeText(put, from, to, 'end');
    el.dispatchEvent(new Event('input', { bubbles: true }));
  }
  handlers.typed = (message) => {
    if ((document.hasFocus() && !message.free) || !front) return;
    const field = () => [document.activeElement, wanted].find((el) => isTyping(el) && front?.el.contains(el) && isUsable(el));
    setInput(message.pad ? 'pad' : 'keys');
    for (const c of text(message.text)) {
      const el = field();
      if (c === '\r' || c === '\n') act('accept');
      else if (c === '\x1b') act('escape');
      else if (c === '\b') { if (el) write(el, '', true); else act('erase'); }
      else if (c >= ' ' && el) write(el, c, false);
      else if (c === ' ') act('secondary');
      else if (c > ' ') front?.letter?.(c);
    }
    for (const key of list(message.keys)) {
      const el = field();
      if (el && ['left', 'right', 'home', 'end'].includes(key) && !el.onAct) {
        const at = { left: el.selectionStart - 1, right: el.selectionEnd + 1, home: 0, end: el.value.length }[key];
        el.setSelectionRange(Math.max(0, at), Math.max(0, at));
      } else if (text(key).toLowerCase() === text(keys.inventory).toLowerCase() && front?.letter?.(key)) continue; // it closes it too
      else if (Object.hasOwn(HANDED, key)) act(HANDED[key]);
    }
  };

  function fromPad(action, source) {
    if (source !== 'keyboard') setInput('pad');
    act(action);
  }

  // ---------------------------------------------------------------- one choice out of a few

  // Two looks for the same job: side by side when everything fits, otherwise one value with arrows
  // that opens into a list. Left and right change it, space opens the list.
  // Enter is for the form around it: there, space, the arrows and the mouse change the value.
  function choice({ options, value, label, onchange }) {
    const all = list(options);
    let index = all.findIndex((o) => o.value === value);
    let draw = () => {};
    const set = (next) => {
      if (next < 0 || next >= all.length || next === index) return;
      index = next;
      draw();
      onchange?.(all[index].value);
    };
    const turn = (by) => { if (all.length) set(index < 0 ? 0 : (index + by + all.length) % all.length); };
    const result = (el, stop) => { draw(); return { el, stop, get value() { return all[index]?.value; } }; };

    if (all.length > 0 && all.length <= 3 && all.reduce((n, o) => n + text(o.label).length, 0) <= 26) {
      const segments = all.map((o, i) => h('span', { class: 'segment', role: 'radio', onclick: () => set(i) }, text(o.label)));
      const el = h('div', { class: 'segments', role: 'radiogroup', tabindex: 0, 'aria-label': label }, segments);
      draw = () => segments.forEach((s, i) => s.setAttribute('aria-checked', String(i === index)));
      el.onAct = (action) => {
        if (action === 'left' && index > 0) set(index - 1);
        else if (action === 'right' && index < all.length - 1) set(index + 1);
        else if (action === 'secondary') turn(1);
        else return false;
        return true;
      };
      return result(el, el);
    }

    const shown = h('span', { class: 'shown' });
    const arrow = (picture, by) => h('span', { class: 'turn', onclick: (e) => { e.stopPropagation(); turn(by); } }, icon(picture));
    const button = h('div', {
      class: 'choose', role: 'combobox', tabindex: 0, 'aria-label': label, 'aria-haspopup': 'listbox', 'aria-expanded': 'false',
    }, arrow('left', -1), shown, arrow('right', 1));
    const rows = h('div', { class: 'choices', role: 'listbox', hidden: true });
    let mark = 0;
    const point = () => [...rows.children].forEach((row, i) => {
      row.toggleAttribute('data-cur', i === mark);
      if (i === mark) row.scrollIntoView({ block: 'nearest' });
    });
    // The list is drawn over everything, at the box, so a panel that clips what sticks out of
    // it (the character screen's) can't cut it off; upwards when there is no room below.
    const place = () => {
      const box = button.getBoundingClientRect();
      const gap = 6;
      Object.assign(rows.style, { position: 'fixed', left: `${box.left}px`, width: `${box.width}px`, right: 'auto', zIndex: 50 });
      const tall = Math.min(rows.scrollHeight, 240);
      const below = window.innerHeight - box.bottom - gap;
      const up = below < tall && box.top - gap > below;
      Object.assign(rows.style, up
        ? { top: 'auto', bottom: `${window.innerHeight - box.top + gap}px`, maxHeight: `${Math.max(80, box.top - gap * 2)}px` }
        : { top: `${box.bottom + gap}px`, bottom: 'auto', maxHeight: `${Math.max(80, below - gap)}px` });
    };
    const shut = () => open(false);
    const moved = (e) => { if (e.target !== rows) open(false); }; // the list's own scrolling isn't a move
    const open = (yes) => {
      rows.hidden = !yes;
      button.setAttribute('aria-expanded', String(yes));
      if (yes) {
        place();
        mark = Math.max(0, index);
        point();
        window.addEventListener('resize', shut);
        document.addEventListener('scroll', moved, { capture: true });
      } else {
        window.removeEventListener('resize', shut);
        document.removeEventListener('scroll', moved, { capture: true });
      }
    };
    rows.append(...all.map((o, i) => h('div', {
      class: 'option',
      role: 'option',
      onmousemove: () => { if (mark !== i) { mark = i; point(); } },
      onclick: () => { set(i); open(false); },
    }, text(o.label))));
    button.addEventListener('click', () => open(rows.hidden));
    button.addEventListener('blur', () => open(false));
    rows.addEventListener('pointerdown', (e) => e.preventDefault()); // keeps the focus on the button
    draw = () => {
      shown.textContent = index < 0 ? t('dialog_choose') : text(all[index].label);
      button.toggleAttribute('data-empty', index < 0);
    };
    button.onAct = (action) => {
      if (rows.hidden) {
        if (action === 'left') turn(-1);
        else if (action === 'right') turn(1);
        else if (action === 'secondary' || (action === 'accept' && document.documentElement.dataset.input === 'pad')) open(true);
        else return false;
        return true;
      }
      if (action === 'up' || action === 'down') {
        mark = Math.max(0, Math.min(all.length - 1, mark + (action === 'up' ? -1 : 1)));
        point();
      } else if (action === 'accept' || action === 'secondary') {
        set(mark);
        open(false);
      } else if (action === 'back') open(false);
      return true;
    };
    return result(h('div', { class: 'choice' }, button, rows), button);
  }

  // ---------------------------------------------------------------- HUD

  // Armour and health as bars over the mini-map, the voice and the other needs under them, money and job on the other
  // side. Like the game's, it stays away until there is something to see. init.hudMode: "auto" (a change,
  // a need running low, or the player holding the show key), "always", or "off".
  const hud = document.getElementById('hud');
  const SHOW = 6000;
  const SHOW_NEED = 4000;
  const LOW = 25;
  const PURSES = { bank: 'bank', cash: 'wallet', dirty: 'cash', society: 'work' };
  const NEEDS = { hunger: 'food', thirst: 'drop' };
  // Only where the game's own HUD is kept away (`own`): what its bars showed.
  const VITALS = { health: 'heart', armour: 'shield', stamina: 'bolt' };
  const JOBS = [
    [/medic|ambul|doctor|m[ée]dec|nurse|hospital/i, 'medkit'],
    [/police|sheriff|officer|trooper|marshal/i, 'star'],
    [/mechan|m[ée]can|tow|garage/i, 'tool'],
    [/taxi|driver|chauffeur|truck|courier/i, 'car'],
  ];
  const real = {}; // what the Luau side says
  const rows = {}; // what the HUD is made of
  const timers = {}; // rows that are up for a moment
  const sums = {}; // what came and went while a money line was up
  let hudMode = 'auto';
  // Shown while the player arranges their screen (edit.js), where there is nothing to see otherwise.
  const SAMPLE = { cash: 1240, bank: 18300, job: 'Mechanic', onDuty: true, health: 82, hunger: 64, thirst: 38 };

  function svg(tag, props, ...children) {
    const el = document.createElementNS('http://www.w3.org/2000/svg', tag);
    for (const [key, value] of Object.entries(props)) el.setAttribute(key, String(value));
    el.append(...children);
    return el;
  }

  // Each piece is a notification made small: a slanted plate, its picture on a block of its colour, a line under it.
  const badge = (picture) => h('span', { class: 'badge' }, icon(picture));
  const under = () => h('i', { class: 'left' });

  // The pictures of the HUD: Phosphor Icons, bold (MIT, phosphoricons.com), and the cup of Tabler Icons (MIT, tabler.io).
  const REAL = {
    'radio': 'M76,12A12,12,0,0,0,64,24V92A24,24,0,0,0,52,112V220a24,24,0,0,0,24,24H180a24,24,0,0,0,24-24V112a24,24,0,0,0-24-24H172V68a12,12,0,0,0-12-12H140a12,12,0,0,0-12,12V88H88V24A12,12,0,0,0,76,12ZM76,112H180V220H76ZM92,128H164V160H92ZM92,178H164V190H92ZM92,200H164V212H92Z',
    'microphone': 'M128,180a52.06,52.06,0,0,0,52-52V64A52,52,0,0,0,76,64v64A52.06,52.06,0,0,0,128,180ZM100,64a28,28,0,0,1,56,0v64a28,28,0,0,1-56,0Zm40,155.22V240a12,12,0,0,1-24,0V219.22A92.14,92.14,0,0,1,36,128a12,12,0,0,1,24,0,68,68,0,0,0,136,0,12,12,0,0,1,24,0A92.14,92.14,0,0,1,140,219.22Z',
    'pizza': 'M243.43,62.05a19.93,19.93,0,0,0-9.06-12.38,205.51,205.51,0,0,0-212.74,0,20,20,0,0,0-6.7,27.48h0l96,157.26a20,20,0,0,0,34.2,0l96-157.26A19.82,19.82,0,0,0,243.43,62.05ZM128,44a180.93,180.93,0,0,1,90.45,24.14L210,82A164.15,164.15,0,0,0,46,82L37.55,68.14A180.93,180.93,0,0,1,128,44ZM83.88,144.06l-20.74-34A20,20,0,0,1,92,128,20.12,20.12,0,0,1,83.88,144.06ZM128,216.36,96.44,164.65A44,44,0,0,0,91.8,88.72a140.45,140.45,0,0,1,105.71,13.74l-8.95,14.66a44,44,0,0,0-45.75,75ZM148,156a20,20,0,0,1,28-18.32l-20.64,33.83A20,20,0,0,1,148,156Z',
    'person-simple-run': 'M152,92a36,36,0,1,0-36-36A36,36,0,0,0,152,92Zm0-48a12,12,0,1,1-12,12A12,12,0,0,1,152,44Zm76,93.4a12,12,0,0,1-7,10.91,66,66,0,0,1-21.47,3.78c-14,0-34.25-3.82-59.77-19a177,177,0,0,1-10.27,21C153.12,162.83,188,183.8,188,232a12,12,0,0,1-24,0c0-18.69-6.95-33.06-21.26-43.94-9.16-7-19.55-11-27.43-13.34-.81,1-1.64,2-2.5,2.95-20,22.87-44.82,34.76-72.25,34.76a97.33,97.33,0,0,1-9.75-.49,12,12,0,1,1,2.39-23.88c52.3,5.22,77.48-45.92,85.79-67.75C84.8,102.46,63.74,118.78,63.51,119a12,12,0,0,1-15-18.72C50.08,99,88,69.44,142.75,106.62c43.1,29.31,68.1,19.92,68.5,19.76a12,12,0,0,1,16.75,11Z',
    'engine': 'M236,100H225L190.83,65.86A19.86,19.86,0,0,0,176.69,60H144V44h20a12,12,0,0,0,0-24H100a12,12,0,0,0,0,24h20V60H64A20,20,0,0,0,44,80v48H28V108a12,12,0,0,0-24,0v64a12,12,0,0,0,24,0V152H44v16.69a19.86,19.86,0,0,0,5.86,14.14l39.31,39.31A19.86,19.86,0,0,0,103.31,228h73.38a19.86,19.86,0,0,0,14.14-5.86L225,188h11a20,20,0,0,0,20-20V120A20,20,0,0,0,236,100Zm-4,64H220a12,12,0,0,0-8.49,3.51L175,204H105L68,167V84H175l36.48,36.49A12,12,0,0,0,220,124h12Z',
    'car': 'M240,100h-8.2L205.08,39.88A20,20,0,0,0,186.8,28H69.2A20,20,0,0,0,50.92,39.88L24.2,100H16a12,12,0,0,0,0,24h4v76a20,20,0,0,0,20,20H68a20,20,0,0,0,20-20V180h80v20a20,20,0,0,0,20,20h28a20,20,0,0,0,20-20V124h4a12,12,0,0,0,0-24ZM71.8,52H184.2l21.33,48H50.47ZM64,196H44V180H64Zm128,0V180h20v16Zm20-40H44V124H212Z',
    'gas-pump': 'M247.8,66.83,228.49,47.51a12,12,0,0,0-17,17L230.83,83.8A4,4,0,0,1,232,86.63V166a6,6,0,0,1-12,0V128a28,28,0,0,0-28-28H180V56a28,28,0,0,0-28-28H72A28,28,0,0,0,44,56V204H32a12,12,0,0,0,0,24H192a12,12,0,0,0,0-24H180V124h12a4,4,0,0,1,4,4v38a30,30,0,0,0,60,0V86.63A27.81,27.81,0,0,0,247.8,66.83ZM68,204V56a4,4,0,0,1,4-4h80a4,4,0,0,1,4,4V204Zm72-92a12,12,0,0,1-12,12H96a12,12,0,0,1,0-24h32A12,12,0,0,1,140,112Z',
    'headlights': 'M164,80a12,12,0,0,1,12-12h64a12,12,0,0,1,0,24H176A12,12,0,0,1,164,80Zm76,84H176a12,12,0,0,0,0,24h64a12,12,0,0,0,0-24Zm0-48H176a12,12,0,0,0,0,24h64a12,12,0,0,0,0-24ZM148,64V192a20,20,0,0,1-20,20H88A84,84,0,0,1,4,127.37C4.34,81.4,42.43,44,88.9,44H128A20,20,0,0,1,148,64Zm-24,4H88.9C55.57,68,28.25,94.71,28,127.54A60,60,0,0,0,88,188h36Z',
    'seatbelt': 'M200,212H89.45l110.18-90.74a12,12,0,1,0-15.26-18.52l-17.78,14.64a83.34,83.34,0,0,0-17-6.55,48,48,0,1,0-43.26,0,83.9,83.9,0,0,0-58,54.49,12,12,0,0,0,22.76,7.62,60.05,60.05,0,0,1,74.54-38.3l-97.26,80.1A12,12,0,0,0,56,236H200a12,12,0,0,0,0-24ZM128,44a24,24,0,1,1-24,24A24,24,0,0,1,128,44Zm76.61,113.51a83.58,83.58,0,0,1,6.88,25.17,12,12,0,0,1-23.86,2.64,59.16,59.16,0,0,0-4.9-17.95,12,12,0,0,1,21.88-9.86Z',
    'door-open': 'M232,212H212V40a20,20,0,0,0-20-20H64A20,20,0,0,0,44,40V212H24a12,12,0,0,0,0,24H232a12,12,0,0,0,0-24Zm-44,0H172V44h16ZM68,44h80V212H68Zm68,84a16,16,0,1,1-16-16A16,16,0,0,1,136,128Z',
    'lock': 'M208,76H180V56A52,52,0,0,0,76,56V76H48A20,20,0,0,0,28,96V208a20,20,0,0,0,20,20H208a20,20,0,0,0,20-20V96A20,20,0,0,0,208,76ZM100,56a28,28,0,0,1,56,0V76H100ZM204,204H52V100H204Zm-60-52a16,16,0,1,1-16-16A16,16,0,0,1,144,152Z',
    'arrow-fat-left': 'M208,68H132V32a12,12,0,0,0-20.49-8.48l-96,96a12,12,0,0,0,0,17l96,96A12,12,0,0,0,132,224V188h76a20,20,0,0,0,20-20V88A20,20,0,0,0,208,68Zm-4,96H120a12,12,0,0,0-12,12v19L41,128l67-67V80a12,12,0,0,0,12,12h84Z',
    'arrow-fat-right': 'M240.49,119.51l-96-96A12,12,0,0,0,124,32V68H48A20,20,0,0,0,28,88v80a20,20,0,0,0,20,20h76v36a12,12,0,0,0,20.49,8.49l96-96A12,12,0,0,0,240.49,119.51ZM148,195V176a12,12,0,0,0-12-12H52V92h84a12,12,0,0,0,12-12V61l67,67Z',
  };
  const CUP = ['M5 11h14v-3h-14z', 'M17.5 11l-1.5 10h-8l-1.5 -10', 'M6 8v-1a2 2 0 0 1 2 -2h8a2 2 0 0 1 2 2v1', 'M15 5v-2'];
  const sign = (name) => (name === 'cup'
    ? svg('svg', { class: 'sign line-sign', viewBox: '1 1 22 22', 'aria-hidden': 'true' }, ...CUP.map((d) => svg('path', { d })))
    : svg('svg', { class: 'sign', viewBox: '0 0 256 256', 'aria-hidden': 'true' }, svg('path', { d: REAL[name] })));

  // The compass over the road: the part of the map, a ring whose marks turn with the way they look and that way in it, and
  // the way in words.
  function buildCompass() {
    const names = Array.from({ length: 8 }, (_, i) => t(`way_${i}`).split('|'));
    const marks = svg('g', { class: 'marks' }, ...Array.from({ length: 24 }, (_, i) =>
      svg('path', { class: i % 6 ? 'tick' : i ? 'tick main' : 'tick north', d: `M0 -27V${i % 6 ? -23.5 : -20.5}`, transform: `rotate(${i * 15})` })));
    const area = h('span', { class: 'area' }), way = h('span', { class: 'way' }), letter = h('b');
    const el = h('div', { id: 'compass' }, area,
      h('div', { class: 'round' }, svg('svg', { viewBox: '-30 -30 60 60', 'aria-hidden': 'true' }, marks), letter), way);
    let shown = 0;
    el.turn = (to, where) => {
      shown += ((to - shown + 540) % 360 + 360) % 360 - 180; // the short way round, never back over the whole ring
      marks.style.transform = `rotate(${-shown}deg)`;
      const name = names[Math.round(to / 45) % 8];
      if (letter.textContent !== name[0]) { letter.textContent = name[0]; way.textContent = name[1] ?? ''; }
      if (area.textContent !== where) area.textContent = where;
    };
    return el;
  }
  handlers.compass = (message) => {
    const on = typeof message.way === 'number';
    rows.compass?.toggleAttribute('data-on', on);
    if (on) rows.compass?.turn(((message.way % 360) + 360) % 360, text(message.area));
  };
  // Health is a wide bar with the armour in four pieces over it; the rest are pictures with a small bar under each, and
  // the microphone has a dash for each step of how far it carries.
  const PICTURES = { voice: 'microphone', thirst: 'cup', hunger: 'pizza', stamina: 'person-simple-run' };
  const PIECES = { armour: 4, voice: 3 };
  function vital(key) {
    const bars = Array.from({ length: PIECES[key] ?? 1 }, () => h('i'));
    const el = h('div', { class: 'vital', 'data-need': key, role: 'meter', 'aria-label': t(`hud_${key}`), 'aria-valuemin': 0, 'aria-valuemax': 100 },
      PICTURES[key] ? sign(PICTURES[key]) : null, h('span', { class: 'bars' }, bars.map((bar) => h('span', {}, bar))));
    return { el, set(value) {
      el.setAttribute('aria-valuenow', value);
      bars.forEach((bar, i) => { bar.style.transform = `scaleX(${Math.max(0, Math.min(1, value / 100 * bars.length - i)).toFixed(3)})`; });
    } };
  }

  // Where they are hurt: a small body beside the bars, seen from behind, there only while something is wrong.
  const BODY = {
    head: 'M20 2a7.5 7.5 0 0 1 0 15a7.5 7.5 0 0 1 0-15z',
    torso: 'M10.5 19.5H29.5L28 45H12z',
    larm: 'M8.5 20L3 42.5L7 44L12 24z',
    rarm: 'M31.5 20L37 42.5L33 44L28 24z',
    lleg: 'M12 47H19.2L17.5 82H10.5z',
    rleg: 'M20.8 47H28L29.5 82H22.5z',
  };
  function figure() {
    const parts = Object.fromEntries(Object.entries(BODY).map(([part, d]) => [part, svg('path', { d })]));
    const el = h('div', { id: 'wounds', role: 'img' }, svg('svg', { viewBox: '0 0 40 84', 'aria-hidden': 'true' }, ...Object.values(parts)));
    return { el, set(value) {
      const found = [...value.matchAll(/([a-z]+)([123])(b?)/g)];
      for (const [part, path] of Object.entries(parts)) {
        const one = found.find(([, name]) => name === part);
        if (one) path.dataset.size = one[2]; else delete path.dataset.size;
        path.toggleAttribute('data-bleeding', one?.[3] === 'b');
      }
      el.toggleAttribute('data-on', found.length > 0);
      el.setAttribute('aria-label', value);
    } };
  }

  function buildHud() {
    const line = (key, picture, words, extra = '') => {
      const round = picture ? badge(picture) : null;
      const left = under();
      return { el: h('div', { class: `line ${extra}`, 'data-line': key }, round, words, left), words, round, left };
    };
    for (const [key, picture] of Object.entries(PURSES)) {
      rows[key] = line(key, picture, h('b', { class: 'money outlined', 'aria-label': t(`hud_${key}`) }));
      rows[`${key}Diff`] = line(key, picture, h('b', { class: 'money outlined' }), 'diff');
    }
    rows.job = line('job', 'work', h('span', { class: 'caps outlined' }));
    rows.gang = line('gang', '', h('span', { class: 'caps outlined' }));
    rows.id = line('id', '', h('span', { class: 'caps outlined' }));
    rows.ammo = line('ammo', 'ammo', h('b', { class: 'money outlined' }));
    for (const key of ['health', 'voice', 'armour', 'hunger', 'thirst', 'stamina']) rows[key] = vital(key);
    rows.compass = buildCompass();
    rows.wounds = figure();
    // Nothing here moves another: what came or went stands beside its line, and what is only there at times is last.
    const row = (key) => h('div', { class: 'purse' }, rows[key].el, rows[`${key}Diff`].el);
    hud.replaceChildren(h('div', { id: 'needs' }, rows.armour.el, rows.health.el,
      h('div', { class: 'under' }, rows.voice.el, rows.thirst.el, rows.hunger.el, rows.stamina.el), rows.wounds.el), rows.compass, h('div', { id: 'lines' },
      row('bank'), row('cash'), rows.job.el, rows.gang.el, rows.id.el, row('society'), row('dirty'), rows.ammo.el));
  }


  function drawHud() {
    const arranging = UI.editing === 'hud';
    const state = arranging ? { ...SAMPLE, ...Object.fromEntries(Object.entries(real).filter(([, v]) => v !== undefined && v !== '')) } : real;
    const own = state.own === true;
    hud.toggleAttribute('data-own', own);
    hud.toggleAttribute('data-nomap', own && state.map === false && !arranging); // no mini-map under the bars
    hud.hidden = !(state.visible || arranging) || hudMode === 'off' || (own && state.off === true);
    const peek = state.peek === true;
    const all = peek || own || state.game === true || hudMode === 'always';
    const on = (key, yes) => rows[key].el.toggleAttribute('data-on', !!yes);
    for (const key of Object.keys(PURSES)) {
      const value = number(state[key]);
      rows[key].words.textContent = money(value);
      on(key, typeof state[key] === 'number' && (timers[key] || (all && (key !== 'dirty' || value > 0 || peek))));
      const sum = timers[key] ? sums[key] : 0;
      on(`${key}Diff`, sum);
      if (sum) {
        rows[`${key}Diff`].words.textContent = (sum > 0 ? '+' : '') + money(sum);
        rows[`${key}Diff`].el.dataset.sign = sum > 0 ? 'up' : 'down';
      }
    }
    const job = text(state.job);
    const off = state.onDuty === false;
    const picture = JOBS.find(([words]) => words.test(job))?.[1] ?? 'work';
    rows.job.words.replaceChildren(job, ...(off ? [h('small', {}, t('hud_off_duty'))] : []));
    rows.job.round.querySelector('path').setAttribute('d', ICONS[picture]);
    rows.job.el.toggleAttribute('data-off', off);
    on('job', job && (all || timers.job));
    const gang = text(state.gang);
    rows.gang.words.textContent = gang;
    on('gang', gang && (all || timers.job));
    rows.id.words.textContent = t('hud_id', { id: text(state.id) });
    on('id', (peek || own) && state.id !== undefined);
    rows.ammo.words.textContent = String(Math.max(0, Math.round(number(state.ammo))));
    on('ammo', own && typeof state.ammo === 'number');
    // The microphone: how far it carries, and lit while they talk.
    const voice = typeof state.voice === 'number' ? Math.max(0, Math.min(2, Math.round(state.voice))) : 1;
    rows.voice.set([33.4, 66.7, 100][voice]);
    const radio = state.radio === true;
    const said = radio ? 'radio' : PICTURES.voice;
    if (rows.voice.el.dataset.sign !== said) {
      rows.voice.el.dataset.sign = said;
      rows.voice.el.querySelector('.sign').replaceWith(sign(said));
    }
    rows.voice.el.toggleAttribute('data-talking', radio || state.talking === true);
    on('voice', typeof state.voice === 'number' || own);
    rows.wounds.set(typeof state.wounds === 'string' ? state.wounds : '');
    for (const key of Object.keys(VITALS)) {
      const known = typeof state[key] === 'number';
      const value = known ? Math.max(0, Math.min(100, Math.round(state[key]))) : 0;
      rows[key].set(value);
      rows[key].el.toggleAttribute('data-low', known && value < LOW && key !== 'armour');
      on(key, own && known);
    }
    for (const key of Object.keys(NEEDS)) {
      const value = Math.max(0, Math.min(100, Math.round(number(state[key], 100))));
      rows[key].set(value);
      rows[key].el.toggleAttribute('data-low', value < LOW);
      on(key, state[key] !== undefined && (all || timers[key] || value < LOW));
    }
  }

  // Puts a row up for a while. On the money side the line under it runs out with the time left.
  function reveal(key, ms) {
    clearTimeout(timers[key]);
    timers[key] = setTimeout(() => { delete timers[key]; delete sums[key]; drawHud(); }, ms);
    if (!rows[key].round) return; // a need's line says how much of it there is
    const { left } = rows[key];
    for (const old of left.getAnimations()) old.cancel();
    const still = matchMedia('(prefers-reduced-motion: reduce)').matches;
    left.animate([{ transform: 'scaleX(1)' }, { transform: `scaleX(${still ? 1 : 0})` }], ms);
  }

  handlers.hud = (message) => {
    // Only what changes in front of the player is news: not the first values, nor those of another character.
    const before = real.visible ? { ...real } : {};
    for (const [key, value] of Object.entries(message)) if (key !== 'action') real[key] = value;
    for (const key of Object.keys(PURSES)) {
      const by = typeof before[key] !== 'number' || typeof real[key] !== 'number' ? 0 : Math.round(number(real[key]) - number(before[key]));
      if (by) { sums[key] = (sums[key] ?? 0) + by; reveal(key, SHOW); }
    }
    const changed = (key) => before[key] !== undefined && text(before[key]) !== text(real[key]);
    if (changed('job') || changed('onDuty') || changed('gang')) reveal('job', SHOW);
    for (const key of Object.keys(NEEDS)) if (number(real[key]) > number(before[key], Infinity)) reveal(key, SHOW_NEED);
    drawHud();
  };

  // While the player arranges the HUD: one of each, to have something to move.
  function samples(on) {
    for (const el of document.querySelectorAll('#notes > [data-sample], #news > [data-sample]')) el.remove();
    if (on) {
      notes.append(h('div', { class: 'note card', 'data-type': 'info', 'data-sample': true }, h('span', { class: 'badge' }, icon('info')), h('div', { class: 'body' }, h('p', {}, t('edit_sample_note')))));
      news.append(h('div', { class: 'got', 'data-sign': 'up', 'data-sample': true }, picture('water'), h('b', { class: 'by' }, '+1'), h('span', { class: 'name' }, t('edit_sample_item'))));
      drawPrompt({ visible: true, text: t('edit_sample_prompt') });
    } else drawPrompt(lastPrompt);
  }

  // ---------------------------------------------------------------- notifications

  const notes = document.getElementById('notes');
  const NOTE_ICONS = { info: 'info', success: 'check', warning: 'alert', error: 'cross' };
  const waiting = [];
  const onScreen = [];

  function notify(message) {
    const note = {
      text: text(message.text),
      title: text(message.title),
      type: Object.hasOwn(NOTE_ICONS, message.type) ? message.type : 'info',
      ms: Math.max(1000, number(message.ms, 5000)),
      tag: typeof message.tag === 'string' ? message.tag : '',
      times: 1,
    };
    const same = [...onScreen, ...waiting].find((n) => n.tag === note.tag && n.text === note.text && n.title === note.title && n.type === note.type);
    if (same) {
      same.times += 1;
      if (same.el) { same.again.textContent = `×${same.times}`; expire(same); }
      return;
    }
    waiting.push(note);
    nextNote();
  }

  // Three at once, the newest on top. The rest wait their turn.
  function nextNote() {
    while (waiting.length && onScreen.length < 3) {
      const note = waiting.shift();
      note.again = h('span', { class: 'again' }, note.times > 1 ? `×${note.times}` : '');
      note.el = h('div', { class: 'note card', 'data-type': note.type },
        h('span', { class: 'badge' }, icon(NOTE_ICONS[note.type])),
        h('div', { class: 'body' }, note.title ? h('strong', {}, note.title) : null, h('p', {}, note.text)),
        note.again,
        h('i', { class: 'left' }));
      onScreen.push(note);
      notes.prepend(note.el);
      expire(note);
    }
  }

  function expire(note) {
    clearTimeout(note.timer);
    // The line under it runs out with its time; said again, it starts over.
    const line = h('i', { class: 'left' });
    note.el.querySelector('.left').replaceWith(line);
    line.animate([{ transform: 'scaleX(1)' }, { transform: 'scaleX(0)' }], { duration: note.ms, fill: 'forwards' });
    note.timer = setTimeout(() => {
      onScreen.splice(onScreen.indexOf(note), 1);
      note.el.dataset.leaving = '';
      setTimeout(() => { note.el.remove(); nextNote(); }, 180);
    }, note.ms);
  }

  handlers.notify = notify;

  // A notice taken off before its time (its `tag`): the one waiting is dropped, the one on screen leaves.
  handlers.notify_close = (message) => {
    const tag = text(message.tag);
    if (!tag) return;
    for (let i = waiting.length - 1; i >= 0; i--) if (waiting[i].tag === tag) waiting.splice(i, 1);
    for (const note of onScreen.filter((n) => n.tag === tag)) { note.ms = 0; expire(note); }
  };

  // The dispatch's calls, at the top right: the one being asked, with its two keys, then those that wait.
  const calls = document.getElementById('calls');
  let callsFrom = 0;
  const since = (s) => (s < 60 ? 'Now' : s < 3600 ? `${Math.floor(s / 60)} min ago` : `${Math.floor(s / 3600)} h ago`);
  // Under the money, where that is on the screen.
  const callsRoom = new ResizeObserver(() => {
    const money = document.getElementById('lines')?.getBoundingClientRect();
    calls.style.top = money?.height > 0 ? `calc(${Math.ceil(money.bottom)}px + var(--u) * 16)` : '';
  });
  handlers.calls = (message) => {
    const money = document.getElementById('lines');
    if (money) callsRoom.observe(money);
    const what = message.calls && typeof message.calls === 'object' ? message.calls : {};
    const before = new Set([...calls.querySelectorAll('.call')].map((el) => el.dataset.id));
    const shown = list(what.list);
    callsFrom = Date.now();
    calls.replaceChildren(...shown.map((c, i) => {
      const units = list(c.going);
      const el = h('article', { class: 'call', 'data-id': String(c.id), 'data-urgent': c.urgent === true, 'data-new': !before.has(String(c.id)), 'data-waits': i > 0 },
        icon(c.urgent ? 'alert' : 'pin'),
        h('header', {}, h('i', { class: 'gem' }), c.code ? h('b', { class: 'code' }, text(c.code)) : null, h('strong', {}, text(c.label))),
        h('div', { class: 'meta' }, h('span', {}, icon('pin'), h('span', { class: 'place' }, text(c.place))), h('span', {}, icon('clock'), h('span', { class: 'since', 'data-age': number(c.age) }, since(number(c.age))))),
        h('p', {}, text(c.text)),
        h('div', { class: 'units', 'data-none': !units.length }, icon('people'), units.length ? `${units.slice(0, 3).map(text).join(', ')}${units.length > 3 ? ` +${units.length - 3}` : ''}` : 'No units responding'),
        i ? null : h('footer', {}, h('span', { class: 'yes' }, h('kbd', {}, text(what.yes)), 'Respond'), h('span', { class: 'no' }, h('kbd', {}, text(what.no)), 'Dismiss')),
        i ? null : h('i', { class: 'left' }));
      if (!i) {
        const left = Math.max(0.1, number(what.left, 20));
        el.querySelector('.left').animate([{ transform: `scaleX(${Math.min(1, left / Math.max(left, number(what.all, left)))})` }, { transform: 'scaleX(0)' }], { duration: left * 1000, fill: 'forwards' });
      }
      return el;
    }), ...(number(what.more) > 0 ? [h('p', { class: 'more' }, `+${number(what.more)} more waiting`)] : []));
  };
  setInterval(() => {
    for (const el of calls.querySelectorAll('.since')) el.textContent = since(number(el.dataset.age) + (Date.now() - callsFrom) / 1000);
  }, 10000);

  // What came into the pockets and what left them: a tile each, for a moment. The same thing again
  // within that moment counts on the tile that is there.
  const news = document.getElementById('news');
  const tiles = new Map(); // name and sign -> {el, by, count, timer}
  handlers.items = (message) => {
    for (const item of list(message.list)) {
      const by = Math.trunc(number(item.by));
      if (!by) continue;
      const key = `${text(item.name)}${by > 0 ? '+' : '-'}`;
      let tile = tiles.get(key);
      if (!tile) {
        tile = { by: 0, sum: h('b', { class: 'by' }) };
        tile.el = h('div', { class: 'got', 'data-sign': by > 0 ? 'up' : 'down' },
          picture(text(item.name)), tile.sum, h('span', { class: 'name' }, text(item.label) || text(item.name)));
        tiles.set(key, tile);
        news.append(tile.el);
        while (news.children.length > 6) news.firstChild.remove();
      }
      tile.by += by;
      tile.sum.textContent = `${tile.by > 0 ? '+' : '−'}${Math.abs(tile.by)}`;
      clearTimeout(tile.timer);
      tile.timer = setTimeout(() => {
        tiles.delete(key);
        tile.el.dataset.leaving = '';
        setTimeout(() => tile.el.remove(), 200);
      }, 3200);
    }
  };

  // ---------------------------------------------------------------- the work in hand

  // In the HUD's own hand, under the money: its name, what to do now, how much is done and the time left.
  const taskBox = document.getElementById('task');
  let taskClock = 0;
  handlers.task = (message) => {
    clearInterval(taskClock);
    taskBox.hidden = !message.open;
    if (!message.open) return;
    const line = (name, ...children) => h('div', { class: `line ${name}`, 'data-line': 'job', 'data-on': true }, ...children);
    const caps = (value) => h('span', { class: 'caps outlined' }, value);
    const of = number(message.count);
    const done = Math.max(0, Math.min(of, number(message.done)));
    const clock = caps('');
    const under = [
      message.note ? caps(text(message.note)) : null,
      typeof message.seconds === 'number' ? clock : null,
      of > 1 ? caps(`${done}/${of}`) : null,
      of > 1 ? h('span', { class: 'gauge-bar' }, h('i', { style: `width:${done / of * 100}%`, 'data-full': done === 0 || done === of })) : null,
    ].filter(Boolean);
    taskBox.replaceChildren(line('what', caps(text(message.title)), disc('work', 33)),
      message.text ? line('now', caps(text(message.text))) : '', under.length ? line('far', ...under) : '');
    const until = performance.now() + number(message.seconds) * 1000;
    const tick = () => {
      const left = Math.max(0, Math.ceil((until - performance.now()) / 1000));
      clock.textContent = `${Math.floor(left / 60)}:${String(left % 60).padStart(2, '0')}`;
      clock.toggleAttribute('data-late', left <= 10);
    };
    if (typeof message.seconds === 'number') { tick(); taskClock = setInterval(tick, 250); }
  };

  // ---------------------------------------------------------------- prompt

  // A white label with the key first, in the row above the game's own button prompts.
  const prompt = document.getElementById('prompt');
  let lastPrompt = { visible: false };
  handlers.prompt = (message) => {
    lastPrompt = message;
    if (UI.editing !== 'hud') drawPrompt(message);
  };
  function drawPrompt(message) {
    prompt.hidden = !message.visible;
    if (!message.visible) return;
    const key = text(message.key) || text(keys.interact);
    prompt.replaceChildren(...(key ? [h('kbd', {}, key)] : []), h('span', { class: 'caps' }, text(message.text)));
  }

  // ---------------------------------------------------------------- names over the world

  // The text of the prompt, standing over points of the world. `worldLabels` gives the texts, `worldLabelsAt` three
  // numbers for each, as often as thirty times a second: from the middle of the screen in half-heights, right and up,
  // and how solid (0: not shown).
  const labels = document.getElementById('labels');
  handlers.worldLabels = (message) => {
    const list = Array.isArray(message.list) ? message.list : [];
    labels.replaceChildren(...list.map(t => h('span', { class: 'caps outlined', style: 'opacity: 0' }, text(t))));
  };
  handlers.worldLabelsAt = (message) => {
    const at = Array.isArray(message.at) ? message.at : [];
    const half = window.innerHeight / 2, middle = window.innerWidth / 2;
    [...labels.children].forEach((el, i) => {
      const [x, y, a] = [at[i * 3], at[i * 3 + 1], at[i * 3 + 2]].map(Number);
      const shown = a > 0 && Number.isFinite(x) && Number.isFinite(y);
      el.style.opacity = shown ? String(Math.min(a, 1)) : '0';
      if (shown) el.style.transform = `translate(${(middle + x * half).toFixed(1)}px, ${(half - y * half).toFixed(1)}px) translate(-50%, -100%)`;
    });
  };

  // ---------------------------------------------------------------- progress

  // It takes no focus: the player goes on playing, and the Luau side listens for the cancel key. The page
  // only does so itself while another screen has the keyboard.
  const progress = document.getElementById('progress');
  let running = null;

  function endProgress() {
    if (!running) return;
    clearTimeout(running.timer);
    running = null;
    progress.hidden = true;
  }

  function cancelProgress() {
    if (!running?.cancel) return false;
    const { id } = running;
    endProgress();
    post('progressCancel', { id });
    return true;
  }

  handlers.progress = (message) => {
    if (!message.open) {
      if (running && (message.id === undefined || message.id === running.id)) endProgress();
      return;
    }
    endProgress();
    const ms = Math.max(0, number(message.ms));
    const fill = h('i');
    running = { id: message.id, cancel: message.cancel === true };
    progress.setAttribute('aria-label', text(message.label));
    progress.replaceChildren(
      h('div', { class: 'text' }, h('span', {}, text(message.label)),
        running.cancel ? h('span', { class: 'stop' }, text(keys.cancel) ? h('kbd', {}, text(keys.cancel)) : null, t('progress_cancel')) : null),
      h('div', { class: 'track' }, fill));
    progress.hidden = false;
    // Uncovered rather than stretched: its colours stay where they are.
    fill.animate([{ clipPath: 'inset(0 100% 0 0 round 99rem)' }, { clipPath: 'inset(0 0 0 0 round 99rem)' }], { duration: ms, fill: 'forwards' });
    // The Luau side closes it. This only covers a close that never comes.
    running.timer = setTimeout(endProgress, ms + 500);
  };

  // ---------------------------------------------------------------- death

  // `seconds` is what is left when the message leaves; the page counts down between messages. The page may
  // not have the mouse here, so the button names the interact key, which works from the game as well.
  const death = document.getElementById('death');
  let down = null;
  const deathLayer = layer(death, 20, {
    key: (action) => action === 'back',
    letter: (key) => isKey(key, 'interact') && !down?.button.hidden && (respawn(), true),
    focus: () => focus(down?.button.hidden ? null : down?.button),
  });

  handlers.death = (message) => {
    clearInterval(down?.tick);
    if (!message.visible) { down = null; deathLayer.hide(); return; }
    const fee = number(message.fee);
    down = {
      until: performance.now() + Math.max(0, number(message.seconds)) * 1000,
      allowed: message.canRespawn === true,
      timer: h('b', { role: 'timer' }),
      line: h('p'),
      button: h('button', { class: 'button primary', onclick: respawn, hidden: true },
        text(message.key) || text(keys.interact) ? h('kbd', {}, text(message.key) || text(keys.interact)) : null,
        fee > 0 ? t('death_respawn_fee', { fee: money(fee) }) : t('death_respawn')),
    };
    down.clock = h('div', { class: 'clock' }, h('span', {}, t('death_timer')), down.timer);
    death.replaceChildren(h('div', { class: 'downed frame' },
      h('div', { class: 'body' }, h('div', { class: 'words' }, h('h1', {}, t('death_title')), down.line), down.clock),
      h('div', { class: 'acts' }, down.button)));
    down.tick = setInterval(drawDeath, 250);
    drawDeath();
    deathLayer.show();
  };

  function drawDeath() {
    if (!down) return;
    const left = Math.max(0, Math.ceil((down.until - performance.now()) / 1000));
    const ready = down.allowed && left === 0;
    down.timer.textContent = `${Math.floor(left / 60)}:${String(left % 60).padStart(2, '0')}`;
    down.line.textContent = t(ready ? 'death_ready' : 'death_wait');
    down.clock.hidden = left === 0;
    const appears = ready && down.button.hidden;
    down.button.hidden = !ready;
    if (appears && front === deathLayer) focus(down.button);
  }

  async function respawn() {
    const mine = down;
    if (!mine || mine.button.disabled) return;
    mine.button.disabled = true;
    const answer = await post('respawn');
    if (down !== mine || answer.ok) return;
    mine.button.disabled = false;
    notify({ type: 'error', text: errorText(answer.error) });
    focus(mine.button);
  }

  // ---------------------------------------------------------------- start

  let lastLook = '';
  let lastDash = '';

  handlers.init = (message) => {
    if (message.keys && typeof message.keys === 'object') keys = { ...keys, ...message.keys };
    // It comes again whenever the player moves their HUD: only start over when the words or the look changed.
    const look = JSON.stringify([message.locale, message.currency, message.theme]);
    const fresh = look !== lastLook;
    lastLook = look;
    if (fresh) {
      strings = { ...DEFAULT_STRINGS };
      for (const [key, value] of Object.entries(message.locale ?? {})) if (typeof value === 'string') strings[key] = value;
      if (message.currency !== undefined) currency = text(message.currency);
      document.documentElement.lang = t('locale_code');
      applyTheme(message.theme);
    }
    hudMode = ['always', 'off'].includes(message.hudMode) ? message.hudMode : 'auto';
    const drive = UI.custom ? UI.custom.load(message) : message.drive;
    // How far the player moved the game's HUD inwards (0 to 1, up to a tenth of the height), and how far
    // down our money starts where the game shows its own.
    const root = document.documentElement.style;
    root.setProperty('--safe', `${Math.max(0, Math.min(1, number(message.safeZone))) * 10}vh`);
    root.setProperty('--shift', `calc(var(--u) * ${Math.max(0, Math.min(800, number(message.hudShift)))})`);
    const dash = JSON.stringify(drive ?? null);
    if (fresh) buildHud();
    if (fresh || dash !== lastDash) UI.drive?.(drive);
    lastDash = dash;
    drawHud();
    if (fresh) for (const redraw of onInit) redraw();
  };

  function start() {
    applyTheme();
    buildHud();
    const pad = window.SixMPad; // the platform's controller helper, with its on-screen keyboard
    if (pad?.bind) pad.bind(document.body, { handle: (action, _el, source) => { fromPad(action, source); return true; } });
    window.addEventListener('message', ({ data }) => {
      if (!data || typeof data !== 'object') return;
      if (data.type === 'sixm-controller') {
        if (!pad?.bind) fromPad(data.action, data.input);
      } else if (typeof data.action === 'string' && Object.hasOwn(handlers, data.action)) handlers[data.action](data);
    });
    post('ready');
  }

  // index.html?demo shows the page in an ordinary browser with made-up data. The game never asks for it.
  document.addEventListener('DOMContentLoaded', () => {
    if (!new URLSearchParams(location.search).has('demo')) start();
    else document.head.append(h('script', { src: 'demo.js', onload: start }));
  });

  return {
    t, has, list, number, text, count, money, weight, date, h, cap, picture, hasPhoto: (name) => PHOTOS.has(name), hint, post, errorText, handlers, onInit,
    layer, focus, stops, step, choice, notify, setInput, svg, sign,
    redrawHud: drawHud, samples,
    get hudOff() { return hudMode === 'off'; },
    get hudMode() { return hudMode; },
    get hasHealth() { return real.health !== undefined; },
    isFront: (l) => front === l,
    get keys() { return keys; },
    isKey,
    get brand() { return brand; },
    get style() { return document.documentElement.dataset.style; },
    get input() { return document.documentElement.dataset.input; },
  };
})();
