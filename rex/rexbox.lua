-- Rexbox: a music player for Rex. It plays a folder of songs shuffled and on repeat in the background,
-- with a floating panel and a menu bar icon. Setup, options and keys are in README.md.

local M = {}

local HOME = os.getenv("HOME")

local function expand(path)
  return (path:gsub("^~", HOME))
end

-- The checkout this file is in, for loading it with dofile. Amber passes it as ctx.dir.
local function checkout()
  local source = debug and debug.getinfo and debug.getinfo(1, "S").source
  return source and source:match("^@?(.*)/rex/[^/]+%.lua$")
end

function M.setup(opts, ctx)
  opts = opts or {}
  local dir = (ctx and ctx.dir) or checkout()
  local app = opts.app and expand(opts.app) or (dir and dir .. "/build/Rexbox.app")
  if not app then
    rex.log("warn", "rexbox: can't tell where the app is; set opts.app")
    return
  end
  local bin = app .. "/Contents/MacOS/rexbox"
  local key = opts.key == nil and "cmd+`" or opts.key

  -- Runs a player command. `quiet` leaves a failure to the caller instead of the log.
  local function call(args, quiet)
    local argv = { bin }
    -- The panel matches the key itself while it has the keys, since Rex doesn't see them then.
    if key then
      argv[#argv + 1] = "--key"
      argv[#argv + 1] = key
    end
    for _, arg in ipairs(args) do
      argv[#argv + 1] = arg
    end
    local result, err = rex.exec(argv, { timeout = 15 })
    if not result then
      rex.log("warn", "rexbox: " .. tostring(err))
    elseif not result.ok and not quiet then
      rex.log("warn", "rexbox: " .. args[1] .. ": " .. result.stdout .. result.stderr)
    end
    return result
  end

  local function cancelled(choice, why)
    if not choice and why ~= "cancelled" then
      rex.log("warn", "rexbox: no picker: " .. tostring(why))
    end
    return not choice
  end

  local function stopped()
    local status = call({ "status" })
    return status and status.stdout:match("^stopped")
  end

  local function choose()
    local result = call({ "list" })
    if not result or not result.ok then
      return
    end
    local items, folders, count = {}, {}, 0
    for path, name, folder, songs in
      result.stdout:gmatch("([^\t\n]+)\t([^\t\n]+)\t([^\t\n]+)\t(%d+)")
    do
      if not folders[folder] then
        folders[folder], count = true, count + 1
      end
      items[#items + 1] =
        { id = path, title = name, subtitle = folder, detail = songs .. " songs", icon = "folder" }
    end
    if #items == 0 then
      -- No music folder yet, or none with songs left. The player opens the folder chooser, then lists the
      -- new playlists in the panel.
      call({ "add-folder" })
      return
    end
    -- With one music folder, every row would say the same thing under its name.
    if count < 2 then
      for _, item in ipairs(items) do
        item.subtitle = nil
      end
    end
    items[#items + 1] = { id = "+add", title = "Add a Music Folder…", icon = "plus" }
    local choice, why =
      rex.ui.pick({ title = "Playlist", placeholder = "Filter playlists", items = items })
    if cancelled(choice, why) then
      return
    end
    if choice == "+add" then
      call({ "add-folder" })
      return
    end
    call({ "show" })
    call({ "play", choice })
  end

  local function action(name, title, description, keywords, run)
    rex.action({
      name = "rexbox_" .. name,
      title = "Rexbox: " .. title,
      description = description,
      category = "Rexbox",
      keywords = "music player " .. keywords,
      run = run,
    })
  end

  action(
    "toggle",
    "Show or Hide the Player",
    "Shows or hides the player. With nothing playing, asks for a playlist first.",
    "song playlist",
    function()
      if stopped() then
        choose()
      else
        call({ "toggle" })
      end
    end
  )
  action(
    "choose",
    "Choose a Playlist…",
    "Plays a playlist from the music folders.",
    "song playlist",
    choose
  )
  action(
    "browse",
    "Show the List",
    "Shows the player with its list of songs and playlists open.",
    "song playlist browse",
    function()
      call({ "browse" })
    end
  )
  action(
    "add_folder",
    "Add a Music Folder…",
    "Adds a folder of playlists, chosen in the folder chooser.",
    "folder playlists library",
    function()
      call({ "add-folder" })
    end
  )
  action(
    "remove_folder",
    "Remove a Music Folder…",
    "Stops listing a music folder. Its files stay where they are.",
    "folder playlists library",
    function()
      local result = call({ "folders" })
      if not result or not result.ok then
        return
      end
      local items = {}
      for path, shown in result.stdout:gmatch("([^\t\n]+)\t([^\t\n]+)") do
        items[#items + 1] = { id = path, title = shown, icon = "folder" }
      end
      if #items == 0 then
        rex.log("info", "rexbox: no music folders to remove")
        return
      end
      local choice, why = rex.ui.pick({ title = "Remove a Music Folder", items = items })
      if cancelled(choice, why) then
        return
      end
      call({ "remove-folder", choice })
    end
  )
  action("quit", "Quit", "Stops the music and quits the player.", "stop quit", function()
    call({ "quit" })
  end)

  if key then
    rex.bind(key, "rexbox_toggle")
  end
end

return M
