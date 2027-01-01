"""Lists the wasted calls of each reviewer. Usage: audit.py <output file>...

It prints only counts and the start of each command, never whole outputs.
"""

import json
import sys

CUT = "Output too large"
FAILED = ("no matches found", "No such file", "command not found")


def calls(path):
    """Yields each finished tool call once, as (tool, input, output, is_error)."""
    uses, seen = {}, set()
    for line in open(path):
        try:
            content = (json.loads(line).get("message") or {}).get("content")
        except ValueError:
            continue
        if not isinstance(content, list):
            continue
        for block in content:
            if block.get("type") == "tool_use":
                uses[block["id"]] = (block["name"], json.dumps(block["input"]))
            elif block.get("type") == "tool_result" and block["tool_use_id"] not in seen:
                seen.add(block["tool_use_id"])
                output = block["content"]
                if not isinstance(output, str):
                    output = " ".join(part.get("text", "") for part in output)
                yield *uses.get(block["tool_use_id"], ("?", "")), output, block.get("is_error", False)


for path in sys.argv[1:]:
    done = list(calls(path))
    print(f"== {path}: {len(done)} calls, {sum(len(c[2]) for c in done)} characters read")
    for tool, given, output, is_error in done:
        problems = [text for text in FAILED if text in output]
        if CUT in output:
            problems.append("output cut")
        if is_error:
            problems.append("error")
        if len(output) > 30_000:
            problems.append(f"{len(output)} characters")
        if problems:
            print(f"  {', '.join(problems)}: {tool} {given[:160]}")
