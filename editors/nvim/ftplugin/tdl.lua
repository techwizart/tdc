if vim.b.did_ftplugin then
  return
end
vim.b.did_ftplugin = 1
local o = vim.opt_local
o.commentstring = "; %s"
o.comments = ":;"
o.expandtab = true
o.shiftwidth = 2
-- Neovim indents lisp on its own. These forms indent their body by two spaces.
o.lisp = true
o.lispwords = "let,rec,for,fn,if,iterate,component,clone,module,def,defn,defpatch,deftype,extern,define-syntax,syntax-rules,outputs"
o.iskeyword = "@,48-57,_,-,?,!,*,<,>,=,+,%"
vim.b.undo_ftplugin = "setlocal commentstring< comments< expandtab< shiftwidth< lisp< lispwords< iskeyword<"
