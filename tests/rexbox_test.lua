-- Tests for rex/rexbox.lua with Rex stubbed out: run `lua tests/rexbox_test.lua` from the repository root.

local root = io.popen("pwd"):read("*l")
local failures = 0

local function check(name, ok, detail)
  if ok then
    print("ok   " .. name)
  else
    failures = failures + 1
    print("FAIL " .. name .. (detail and (": " .. detail) or ""))
  end
end

local function equal(name, got, want)
  check(name, got == want, string.format("got %q, want %q", tostring(got), tostring(want)))
end

-- Loads the plugin with a stub `rex` and returns what it registered. `replies` maps a player command
-- to its stdout; `pick` is what the picker returns.
local function load(opts, ctx, replies, pick)
  local seen = { calls = {}, binds = {}, actions = {}, logs = {}, picks = {} }
  rex = {
    log = function(level, message)
      seen.logs[#seen.logs + 1] = level .. " " .. message
    end,
    bind = function(key, name)
      seen.binds[#seen.binds + 1] = key .. " -> " .. name
    end,
    action = function(def)
      seen.actions[def.name] = def
    end,
    exec = function(argv, _options)
      seen.calls[#seen.calls + 1] = argv
      local command = argv[2] == "--key" and argv[4] or argv[2]
      return { ok = true, stdout = (replies or {})[command] or "", stderr = "" }
    end,
    ui = {
      pick = function(p)
        seen.picks[#seen.picks + 1] = p
        return pick
      end,
    },
  }
  dofile(root .. "/rex/rexbox.lua").setup(opts, ctx)
  return seen
end

local function line(argv)
  return table.concat(argv, " ")
end

local dir = "/plugins/ugurcancaykara/rexbox"
local bin = dir .. "/build/Rexbox.app/Contents/MacOS/rexbox"

do
  local seen = load(nil, { dir = dir }, { status = "playing\thouse\tSong\n" })
  equal("binds cmd+` by default", seen.binds[1], "cmd+` -> rexbox_toggle")
  local names = {}
  for name in pairs(seen.actions) do
    names[#names + 1] = name
  end
  table.sort(names)
  equal(
    "registers its actions",
    table.concat(names, " "),
    "rexbox_add_folder rexbox_browse rexbox_choose rexbox_quit rexbox_remove_folder rexbox_toggle"
  )
  equal(
    "titles start with Rexbox",
    seen.actions.rexbox_toggle.title,
    "Rexbox: Show or Hide the Player"
  )

  seen.actions.rexbox_toggle.run()
  equal("runs the app in Amber's checkout", seen.calls[1][1], bin)
  equal("passes the key first", line(seen.calls[1]), bin .. " --key cmd+` status")
  equal("toggles while playing", line(seen.calls[2]), bin .. " --key cmd+` toggle")
end

do
  local seen = load({ key = false }, { dir = dir }, { status = "stopped\n" })
  equal("key = false binds nothing", #seen.binds, 0)
  seen.actions.rexbox_toggle.run()
  equal("key = false passes no key", line(seen.calls[1]), bin .. " status")
  equal("asks for a folder when there are no playlists", line(seen.calls[3]), bin .. " add-folder")
end

do
  local seen = load({ app = "~/Apps/Rexbox.app", key = "ctrl+cmd+m" }, nil, {})
  equal("binds a custom key", seen.binds[1], "ctrl+cmd+m -> rexbox_toggle")
  seen.actions.rexbox_browse.run()
  equal(
    "expands ~ in app",
    line(seen.calls[1]),
    os.getenv("HOME") .. "/Apps/Rexbox.app/Contents/MacOS/rexbox --key ctrl+cmd+m browse"
  )
end

do
  local seen = load(nil, nil, {})
  seen.actions.rexbox_quit.run()
  equal(
    "without Amber, finds the checkout it was loaded from",
    line(seen.calls[1]),
    root .. "/build/Rexbox.app/Contents/MacOS/rexbox --key cmd+` quit"
  )
end

do
  local list = "/m/a/house\thouse\t~/Music\t12\n/m/a/jazz\tjazz\t~/Music\t3\n"
  local seen = load(
    { key = false },
    { dir = dir },
    { status = "stopped\n", list = list },
    "/m/a/jazz"
  )
  seen.actions.rexbox_toggle.run()
  local items = seen.picks[1].items
  equal("lists every playlist plus Add", #items, 3)
  equal("names the playlist", items[2].title, "jazz")
  equal("counts its songs", items[2].detail, "3 songs")
  equal("drops the folder when there's only one", items[1].subtitle, nil)
  equal("shows the player", line(seen.calls[3]), bin .. " show")
  equal("plays the choice", line(seen.calls[4]), bin .. " play /m/a/jazz")
end

do
  local list = "/m/a/house\thouse\t~/Music\t12\n/n/b/rock\trock\t~/Other\t4\n"
  local seen = load({ key = false }, { dir = dir }, { list = list })
  seen.actions.rexbox_choose.run()
  equal("names the folder with two music folders", seen.picks[1].items[2].subtitle, "~/Other")
  equal("a cancelled pick plays nothing", #seen.calls, 1)
end

do
  local seen = load({ key = false }, { dir = dir }, { folders = "" })
  seen.actions.rexbox_remove_folder.run()
  equal(
    "says when there's no folder to remove",
    seen.logs[1],
    "info rexbox: no music folders to remove"
  )
end

if failures > 0 then
  print(failures .. " failed")
  os.exit(1)
end
print("all passed")
