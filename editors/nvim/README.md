# tdl for Neovim

Needs Neovim 0.11 or newer and `tdl` on the `PATH`. No other plugin is required; blink.cmp, which-key and lualine are used when present.

```lua
-- lazy.nvim
return {
  dir = "/path/to/tdc/editors/nvim",
  name = "tdl.nvim",
  lazy = false,
  config = function(_, opts) require("tdl").setup(opts) end,
  opts = { live = true, keys = "<leader>cT" },
}
```

**While typing.** Suggestions for operators, parameters, menu values, names in scope, fields of records and modules. Errors appear after a short
pause. `K` shows help, `gd` goes to the definition, code actions repair a misspelled name.

**From TouchDesigner.** When a file is opened, `tdl` connects to the host in `tdl.toml` and only reads: present values stand behind the names, `K` adds
value, cook time and errors, and operators of your own are suggested inside `(external "...")`. Values are read again when you save, not all the time,
because every look takes TouchDesigner a moment. `live = false` turns this off at the start.

| Key | `:Tdl` | |
|---|---|---|
| `<leader>cTs` | `send` | Shows the size of the change, asks, then sends. Deletions and resets are named in the question |
| `<leader>cTp` | `plan` | Lists what would change, sends nothing |
| `<leader>cTl` | `live` | Live values on or off |
| `<leader>cTu` | `update` | Read the values again |
| `<leader>cTo` | `look` | Cooks the operator under the cursor once and shows it. A cook moves an oscillator forward |
| `<leader>cTi` | `image` | Picture of the image operator under the cursor |
| `<leader>cTr` | `repl` | REPL. `:look clock` reads an operator, `:help` lists the commands |
| `<leader>cTe` | `eval` | Definition around the cursor, or the selection, to the REPL |
| `<leader>cTf` | `load` | Saves the file and loads it into the REPL |
| `<leader>cTa` | `layout` | Arranges the network and refreshes the notes |
| `<leader>cTc` | `learn` | Custom operators: asks TouchDesigner for installed plugins, then they are suggested too |
| `<leader>cTd` | `doctor` | Checks the connection |

Status line: `function() return require("tdl").status() end`.

`send` saves all files and uses `tdl plan` and `tdl apply` like the command line. A script such as `send.sh` with checks of its own is not run.
