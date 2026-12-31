" Typed Lisp for TouchDesigner
if exists("b:current_syntax")
  finish
endif

syntax match tdlSymbol "[^][(){}\" \t;]\+" contains=NONE
syntax match tdlNumber "\v[^][(){}" \t;]@1<![-+]?(\d+(\.\d*)?|\.\d+)([eE][-+]?\d+)?[^][(){}" \t;]@!"
syntax keyword tdlBoolean true false
syntax match tdlKeyword ":[^][(){}\" \t;]\+"
syntax match tdlType "\v[^][(){}" \t;]@1<!(F32|F64|Int|Bool|Str|Signal|List|Ref|Stream|CHOP|TOP|SOP|POP|DAT|COMP|MAT|OP)[^][(){}" \t;]@!"
syntax match tdlClass "td/\w\+"
syntax match tdlSpecial "\v\(@1<=(let|-\>|if|for|outputs|get|fn|state|next|prev|rec|iterate|clone|component|begin|td-expr|py-expr|asset|asset-data|syntax-rules)[^][(){}" \t;]@!"
syntax match tdlBuiltin "\v\(@1<=(ref|direct|channel|param|port|external|none|bind|opaque|export|with|pulse|keep-observed|reset-to-default|separate-ports|lag|resample|reduce|cross|black-like|select|clamp|min|max|mod|abs|neg|floor|sqrt|sin-cycle|cos-cycle|sin-rad|cos-rad|sin-deg|cos-deg|map|filter|fold|zip|range|sort-by|concat|reverse|count|at|str|vec|assert|and|or|not|not\=|seconds|frames|samples|hz|degrees|radians|cycles|to-seconds|to-radians|to-degrees|to-cycles|magnitude|f32|f64|int|op-class|op-family|op-id|class-family|class-params)[^][(){}" \t;]@!"
syntax match tdlBuiltin "\v\(@1<=[-+*/<>=]\=?[^][(){}" \t;]@!"
syntax match tdlControl "\v\(@1<=(slider|toggle|button|hold|choice|combo|text|file|save-file|folder|pick|python|sequence|color|rgba|xy|xyz|xyzw|uv|uvw|wh)[^][(){}" \t;]@!"
syntax match tdlDefine "\v\(@1<=(module|use|def|defn|defpatch|deftype|define-syntax)[^][(){}" \t;]@!" nextgroup=tdlName skipwhite
syntax match tdlName "[^][(){}\" \t;]\+" contained
syntax match tdlSpecial "\v\.\.\.|[^][(){}" \t;]@1<!_[^][(){}" \t;]@!"
syntax region tdlString start=+"+ skip=+\\.+ end=+"+ oneline
syntax match tdlComment ";.*$" contains=tdlTodo,@Spell
syntax keyword tdlTodo TODO FIXME NOTE contained
syntax match tdlBracket "[][(){}]"

highlight default link tdlNumber Number
highlight default link tdlBoolean Boolean
highlight default link tdlKeyword Identifier
highlight default link tdlType Type
highlight default link tdlClass Type
highlight default link tdlSpecial Statement
highlight default link tdlBuiltin Function
highlight default link tdlControl Function
highlight default link tdlDefine Keyword
highlight default link tdlName Title
highlight default link tdlString String
highlight default link tdlComment Comment
highlight default link tdlTodo Todo
highlight default link tdlBracket Delimiter

syntax sync minlines=200
let b:current_syntax = "tdl"
