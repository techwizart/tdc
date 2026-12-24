num=r'[+-]?(?:\d*\.\d+|\d+)(?:[Ee][+-]?\d+)?'
patterns={
'default':r"\bdefault(?: value| setting)?(?: is| of| to|:| =|s to)?\s*\(?("+num+r"|on|off|true|false)(?!\w|\.\d)",
'range':r"(?:range(?:s| is|d)?(?: of| from| between|:)?|between|from|values? of|within|clamped to)\s*\[?\(?("+num+r")\s*(?:to|and|through|,|–|\.\.)\s*("+num+r")(?!\w|\.\d)"}
