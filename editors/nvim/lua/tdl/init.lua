--- Typed Lisp for TouchDesigner: language server, REPL, live values and sending. See editors/nvim/README.md in tdc.
local M = {}

M.options = {
  cmd = "tdl",
  -- Connect to the TouchDesigner of the project when a file is opened. Only reads.
  live = true,
  -- Prefix of the keys, or false for none.
  keys = "<leader>cT",
}
M.live = { state = "off", text = "" }
local repl = {}

local function say(text, level)
  vim.notify(text, level or vim.log.levels.INFO, { title = "tdl" })
end

local function root(buf)
  local name = vim.api.nvim_buf_get_name(buf or 0)
  return vim.fs.root(name ~= "" and name or vim.fn.getcwd(), "tdl.toml")
end

local function project()
  local r = root()
  if not r then
    say("no tdl.toml above this file", vim.log.levels.WARN)
  end
  return r
end

--- Runs `tdl ARGS` in the project and gives the decoded answer to `done(value, code)`.
local function run(dir, args, done)
  local cmd = vim.list_extend({ M.options.cmd, "--project", dir }, args)
  vim.system(cmd, { text = true, cwd = dir }, function(r)
    local ok, v = pcall(vim.json.decode, r.stdout or "", { luanil = { object = true, array = true } })
    vim.schedule(function()
      done(ok and v or { diagnostics = { { code = "", message = r.stderr or "no answer" } } }, r.code)
    end)
  end)
end

local function reasons(v)
  local lines = {}
  for _, d in ipairs(v.diagnostics or {}) do
    lines[#lines + 1] = ("%s: %s"):format(d.code, d.message)
  end
  for _, c in ipairs(v.conflicts or {}) do
    lines[#lines + 1] = ("changed here and in TouchDesigner: %s (`tdl sync resolve %s source` or `live`)"):format(c.address, c.address)
  end
  return #lines > 0 and table.concat(lines, "\n") or "tdl failed"
end

local function client()
  return vim.lsp.get_clients({ name = "tdl", bufnr = 0 })[1]
end

local function command(name, args, done)
  local c = client()
  if not c then
    return say("the language server is not running here", vim.log.levels.WARN)
  end
  c:request("workspace/executeCommand", { command = name, arguments = args }, function(_, r)
    if done then
      done(r)
    end
  end, 0)
end

-- ---- sending

local words = { create = "new", delete = "deleted", set = "changed", wire = "rewired", rename = "renamed", text = "new text" }

local function summary(changes)
  local parts = {}
  for _, k in ipairs({ "create", "set", "wire", "text", "rename", "delete" }) do
    if (changes[k] or 0) > 0 then
      parts[#parts + 1] = ("%d %s"):format(changes[k], words[k])
    end
  end
  return table.concat(parts, ", ")
end

--- Compares the program with TouchDesigner. `done(plan, file, dir)` runs when something can be sent.
local function plan(done)
  local dir = project()
  if not dir then
    return
  end
  vim.cmd("silent! wall")
  local file = vim.fn.tempname() .. ".json"
  run(dir, { "plan", "--out", file }, function(v, code)
    if code ~= 0 or v.conflicts and #v.conflicts > 0 then
      return say(reasons(v), vim.log.levels.ERROR)
    end
    if #(v.operations or {}) == 0 then
      return say("TouchDesigner is up to date")
    end
    done(v, file, dir)
  end)
end

local function apply(v, file, dir)
  run(dir, { "apply", file, "--expect-revision", v.base_revision, "--expect-plan", v.plan_hash }, function(r, code)
    if code == 5 then
      return say("the answer was lost; run `tdl recover` in the project", vim.log.levels.ERROR)
    elseif code ~= 0 then
      return say(reasons(r), vim.log.levels.ERROR)
    end
    say("sent: " .. summary(v.changes))
    if (v.changes.create or 0) > 0 then
      run(dir, { "layout" }, function() end)
    end
    if M.live.state == "connected" then
      command("tdl.live.refresh")
    end
  end)
end

--- Shows what would change and sends it after a confirmation.
function M.send()
  plan(function(v, file, dir)
    local need = v.approvals_missing or {}
    local prompt = "Send to TouchDesigner: " .. summary(v.changes)
    if #need > 0 then
      local shown = vim.list_slice(need, 1, 8)
      prompt = prompt .. "\nApprove " .. table.concat(shown, ", ") .. (#need > 8 and (" and %d more"):format(#need - 8) or "")
    end
    vim.ui.select({ "Send", "Cancel" }, { prompt = prompt }, function(choice)
      if choice ~= "Send" then
        return
      end
      if #need == 0 then
        return apply(v, file, dir)
      end
      local args = { "plan", "--out", file }
      for _, a in ipairs(need) do
        vim.list_extend(args, { "--approve", a })
      end
      run(dir, args, function(again, code)
        if code ~= 0 or #(again.approvals_missing or {}) > 0 then
          return say("the network changed in the meantime; send again", vim.log.levels.WARN)
        end
        apply(again, file, dir)
      end)
    end)
  end)
end

local function show(lines, title)
  local buf = vim.api.nvim_create_buf(false, true)
  vim.api.nvim_buf_set_lines(buf, 0, -1, false, lines)
  vim.bo[buf].bufhidden, vim.bo[buf].modifiable = "wipe", false
  vim.cmd("botright " .. math.min(#lines + 1, 15) .. "split")
  vim.api.nvim_win_set_buf(0, buf)
  vim.wo.winbar = title
  vim.keymap.set("n", "q", "<cmd>close<cr>", { buffer = buf })
end

--- Lists what would change. Sends nothing.
function M.plan()
  plan(function(v)
    local lines = {}
    for _, o in ipairs(v.operations) do
      local what = o.field or o.slot and ("input " .. o.slot) or ""
      local value = o.after ~= nil and (" -> " .. vim.json.encode(o.after)) or ""
      lines[#lines + 1] = ("%-11s %s %s%s"):format(o.kind, o.id, what, value):gsub("%s+$", "")
    end
    show(lines, "tdl: " .. summary(v.changes) .. "  (q closes, nothing was sent)")
  end)
end

-- ---- REPL

function M.repl()
  if repl.job and vim.fn.jobwait({ repl.job }, 0)[1] == -1 then
    if #vim.fn.win_findbuf(repl.buf) == 0 then
      vim.cmd("botright 12split")
      vim.api.nvim_win_set_buf(0, repl.buf)
      vim.cmd("normal! G")
      vim.cmd("wincmd p")
    end
    return repl
  end
  local dir = root() or vim.fn.expand("%:p:h")
  vim.cmd("botright 12new")
  repl.buf = vim.api.nvim_get_current_buf()
  repl.job = vim.fn.jobstart({ M.options.cmd, "--project", dir, "repl" }, { term = true, cwd = dir })
  vim.cmd("normal! G")
  vim.cmd("wincmd p")
  return repl
end

local function feed(text)
  vim.fn.chansend(M.repl().job, vim.trim(text) .. "\n")
end

--- The definition around the cursor: it starts with a bracket in the first column.
local function definition()
  local first = vim.fn.search("^(", "bcnW")
  if first == 0 then
    return
  end
  local after = vim.fn.search("^(", "nW")
  local lines = vim.api.nvim_buf_get_lines(0, first - 1, after > 0 and after - 1 or -1, false)
  while #lines > 0 and (lines[#lines]:match("^%s*$") or lines[#lines]:match("^%s*;")) do
    table.remove(lines)
  end
  return table.concat(lines, "\n")
end

--- Sends the selection, or the definition around the cursor, to the REPL.
function M.eval(from, to)
  local text = from and table.concat(vim.api.nvim_buf_get_lines(0, from - 1, to, false), "\n") or definition()
  if text then
    feed(text)
  end
end

function M.eval_selection()
  local lines = vim.fn.getregion(vim.fn.getpos("v"), vim.fn.getpos("."), { type = vim.fn.mode() })
  vim.api.nvim_feedkeys(vim.keycode("<esc>"), "n", false)
  feed(table.concat(lines, "\n"))
end

--- Loads the whole file into the REPL.
function M.load()
  vim.cmd("silent! write")
  feed(":load " .. vim.fn.expand("%:p"))
end

-- ---- TouchDesigner

--- Calls `done(names)` with the operators that the word under the cursor stands for.
local function operators(done)
  local c = client()
  if not c then
    return say("the language server is not running here", vim.log.levels.WARN)
  end
  command("tdl.operators", { vim.lsp.util.make_position_params(0, c.offset_encoding) }, function(names)
    if not names or #names == 0 then
      return say("no operator here; the file must compile first", vim.log.levels.WARN)
    end
    done(names)
  end)
end

--- Cooks the operator under the cursor once and shows its values, errors and time.
function M.look()
  operators(function(names)
    local args = vim.list_extend({ "observe" }, vim.list_slice(names, 1, 16))
    run(root(), vim.list_extend(args, { "--cook", "--samples", "4" }), function(v, code)
      if code ~= 0 then
        return say(reasons(v), vim.log.levels.ERROR)
      end
      local lines = {}
      for _, o in ipairs(v.operators) do
        lines[#lines + 1] = ("%s  %s  %.3f ms"):format(o.name, o.class, o.cook.cpu_ms)
        for _, k in ipairs({ "errors", "warnings" }) do
          for l in vim.gsplit(o[k] or "", "\n", { trimempty = true }) do
            lines[#lines + 1] = "  " .. k:sub(1, -2) .. ": " .. l
          end
        end
        for _, ch in ipairs(o.channels or {}) do
          local values = vim.tbl_map(function(x)
            return ("%.4g"):format(x)
          end, ch.values)
          lines[#lines + 1] = ("  %-8s %s"):format(ch.name, table.concat(values, "  "))
        end
        if o.size then
          lines[#lines + 1] = ("  image %dx%d"):format(o.size[1], o.size[2])
        end
      end
      vim.lsp.util.open_floating_preview(lines, "text", { border = "rounded", focus_id = "tdl" })
    end)
  end)
end

--- Opens a picture of the image operator under the cursor.
function M.image()
  operators(function(names)
    local file = vim.fn.tempname() .. ".jpg"
    run(root(), { "observe", names[1], "--cook", "--preview", file }, function(v, code)
      local o = (v.operators or {})[1]
      if code ~= 0 or not o then
        return say(reasons(v), vim.log.levels.ERROR)
      elseif vim.fn.filereadable(file) == 0 then
        return say(names[1] .. ": " .. (o.preview_unsupported or "no picture"), vim.log.levels.WARN)
      end
      vim.ui.open(file)
    end)
  end)
end

function M.toggle()
  command(M.live.state == "off" and "tdl.live.start" or "tdl.live.stop")
end

function M.refresh()
  command(M.live.state == "off" and "tdl.live.start" or "tdl.live.refresh")
end

--- Checks the connection and names what is wrong.
function M.doctor()
  local dir = project()
  if dir then
    run(dir, { "doctor", "--format", "json" }, function(v)
      show(vim.split(vim.inspect(v), "\n"), "tdl doctor  (q closes)")
    end)
  end
end

function M.layout()
  local dir = project()
  if dir then
    run(dir, { "layout" }, function(v, code)
      say(code == 0 and ("sorted: %d moved, %d notes"):format(v.moved, v.notes) or reasons(v))
    end)
  end
end

--- Learns the custom operators that are installed in TouchDesigner.
function M.learn()
  local dir = project()
  if dir then
    run(dir, { "schema", "learn" }, function(v, code)
      if code ~= 0 then
        return say(reasons(v), vim.log.levels.ERROR)
      end
      local names = vim.tbl_map(function(c)
        return c.class
      end, v.learned or {})
      say(#names > 0 and ("learned: " .. table.concat(names, ", ")) or "TouchDesigner has no custom operators")
    end)
  end
end

--- For a status line, such as lualine: { function() return require("tdl").status() end }
function M.status()
  return vim.bo.filetype == "tdl" and ({ connected = "TD live", error = "TD offline" })[M.live.state] or ""
end

local function keys(buf)
  local p = M.options.keys
  if not p then
    return
  end
  local function map(k, f, desc, mode)
    vim.keymap.set(mode or "n", p .. k, f, { buffer = buf, desc = desc })
  end
  map("s", M.send, "Send to TouchDesigner")
  map("p", M.plan, "Plan: what would change")
  map("l", M.toggle, "Live values on/off")
  map("u", M.refresh, "Update live values")
  map("o", M.look, "Look at operator (cooks it once)")
  map("i", M.image, "Image of operator")
  map("r", M.repl, "REPL")
  map("e", M.eval, "Definition to REPL")
  map("e", M.eval_selection, "Selection to REPL", "x")
  map("f", M.load, "File to REPL")
  map("a", M.layout, "Arrange network and notes")
  map("c", M.learn, "Custom operators: learn from TouchDesigner")
  map("d", M.doctor, "Doctor: check the connection")
  local ok, which = pcall(require, "which-key")
  if ok then
    which.add({ { p, group = "TouchDesigner", buffer = buf } })
  end
end

function M.setup(options)
  M.options = vim.tbl_extend("force", M.options, options or {})
  vim.filetype.add({ extension = { tdl = "tdl" } })
  vim.lsp.config("tdl", {
    cmd = { M.options.cmd, "lsp" },
    filetypes = { "tdl" },
    root_markers = { "tdl.toml", ".git" },
    init_options = { live = M.options.live },
    handlers = {
      ["tdl/live"] = function(_, v)
        local before = M.live.state
        M.live = v
        if v.state == "error" and before ~= "error" then
          say("TouchDesigner: " .. v.text, vim.log.levels.WARN)
        elseif v.state == "connected" and before ~= "connected" then
          say("TouchDesigner connected: " .. v.text)
        end
        vim.cmd("redrawstatus")
      end,
    },
    on_attach = function(_, buf)
      vim.lsp.inlay_hint.enable(true, { bufnr = buf })
    end,
  })
  if vim.fn.executable(M.options.cmd) == 1 then
    vim.lsp.enable("tdl")
  end
  vim.api.nvim_create_autocmd("FileType", {
    group = vim.api.nvim_create_augroup("tdl", { clear = true }),
    pattern = "tdl",
    callback = function(e)
      if vim.fn.executable(M.options.cmd) ~= 1 then
        say(M.options.cmd .. " is not on the PATH", vim.log.levels.ERROR)
      end
      keys(e.buf)
    end,
  })
  local actions = {
    send = M.send, plan = M.plan, live = M.toggle, update = M.refresh, look = M.look, image = M.image, repl = M.repl, load = M.load,
    layout = M.layout, doctor = M.doctor, learn = M.learn,
  }
  vim.api.nvim_create_user_command("Tdl", function(a)
    local f = a.args == "eval" and function()
      M.eval(a.range > 0 and a.line1 or nil, a.line2)
    end or actions[a.args]
    if f then
      f()
    else
      say("unknown: " .. a.args, vim.log.levels.WARN)
    end
  end, {
    nargs = 1,
    range = true,
    desc = "TouchDesigner program: send, plan, live, look, repl, ...",
    complete = function(lead)
      local v = vim.tbl_keys(actions)
      v[#v + 1] = "eval"
      table.sort(v)
      return vim.tbl_filter(function(x)
        return vim.startswith(x, lead)
      end, v)
    end,
  })
end

return M
