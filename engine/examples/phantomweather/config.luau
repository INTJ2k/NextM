-- Phantom Weather configuration. Edit, then `restart phantomweather`
-- in the server console.
-- Created by BlckPhantom
Config = {
    -- Christmas: between these days (month-day, the server's clock) it
    -- snows by itself, changing between the looks in `rotation`. The
    -- switch for it is in the panel too. Before and after, the server's
    -- own weather is left alone.
    christmas = {
        auto = true,
        from = "12-01",
        to = "01-06",
        rotation = { "flurries", "snow", "snow", "heavysnow", "frost" },
        -- How long each look stays, real minutes: between these two.
        minutes = { 10, 25 },
    },

    -- The winter looks. The game has no snow, so each one is a weather the
    -- game does have (`game`) with our own snow drawn over it:
    --   flakes  how much falls          wind   how hard it blows
    --   haze    white-ish air           frost  ice on the edges of the screen
    -- All four go from 0 to 1. `ground = true` also paints the textures
    -- listed under `ground` below. Add looks of your own here: they show in
    -- the panel by themselves.
    winter = {
        { name = "flurries", label = "Flurries", game = "overcast", flakes = 0.2, wind = 0.1, haze = 0.2, frost = 0 },
        { name = "snow", label = "Snow", game = "overcast", flakes = 0.55, wind = 0.2, haze = 0.4, frost = 0.15, ground = true },
        { name = "heavysnow", label = "Heavy snow", game = "fog", flakes = 0.85, wind = 0.35, haze = 0.6, frost = 0.35, ground = true },
        { name = "blizzard", label = "Blizzard", game = "fog", flakes = 1, wind = 1, haze = 0.85, frost = 0.7, ground = true },
        { name = "frost", label = "Frosty", game = "clear", flakes = 0, wind = 0, haze = 0.4, frost = 0.6 },
    },

    -- Seconds a change takes on screen (the game's own takes 30).
    blend = 30,

    -- EXPERIMENT, not tried in the game yet: white ground. FasterMP can put
    -- a picture on a texture of the world, so with the ids of the road and
    -- grass textures here, they turn to snow while it snows. Nobody has
    -- listed those ids yet. To find one: look at the ground, press F9, type
    -- `tex pick`, and put the 0x... it prints here. At most 64.
    ground = {
        -- "0x0123456789abcdef",
    },

    -- Commands. `panel` opens the window: staff get all of it, players the
    -- page with their own settings. `set` is for staff and the console.
    commands = { panel = "weatherui", set = "setweather" },

    -- Who may change the weather: server admins always, anyone the server's
    -- permissions.txt allows this, and with XEL running, staff whose group
    -- has this permission (the one XEL's own weather menu asks for).
    admin_ace = "phantomweather.admin",
    xel_permission = "admin.world",

    -- What a player starts with. They change their own in the panel.
    -- quality: "off", "low", "normal" or "high".
    player = { quality = "normal", sound = true, frost = true },

    -- Colours of the window.
    colours = { teal = "#2ee6c8", amber = "#ffb547" },

    -- Texts players read. Translate freely. %s is filled in.
    text = {
        sunny = "Sunny", clear = "Clear", clouds = "Clouds", overcast = "Overcast", fog = "Fog",
        drizzle = "Drizzle", rain = "Rain", thunder = "Thunder", hurricane = "Hurricane", none = "Each player's own",
        no_admin = "Only staff can change the weather.",
        set = "Weather: %s.",
        set_christmas = "Christmas weather: snow that changes by itself.",
        set_cycle = "The weather changes by itself.",
        unknown = "No weather called %s. Try: %s",
        failed = "That didn't work: %s",
        -- The window
        weather = "Weather", time = "Time", view = "My view",
        now = "Right now", winter = "Winter", game = "Game weather", itself = "By itself",
        christmas = "Christmas", christmas_info = "Snow that changes by itself",
        cycle = "Normal", cycle_info = "The game's weathers in turn",
        tune = "Fine tune", flakes = "Snowfall", wind = "Wind", haze = "White air", frost = "Frost",
        instant = "Change at once", auto = "Snow every Christmas",
        held = "Stays until changed", next = "Changes in %s min", server = "Set by the server",
        clock = "Clock", stop = "Stop", run = "Run", speed = "Speed", a_minute = "%s s = 1 game minute",
        dawn = "Dawn", noon = "Noon", dusk = "Dusk", night = "Night",
        quality = "Snow detail", off = "Off", low = "Low", normal = "Normal", high = "High",
        sound = "Wind sound", edges = "Frost on the screen",
        view_info = "Only for you. Lower the detail if your game runs slower in the snow.",
        close = "close", page = "page",
    },
}
