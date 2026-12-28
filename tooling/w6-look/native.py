"""on the box: native.py <settings file>   turns Native mode on in a sample copy's own settings"""
import json, sys, os
f = sys.argv[1]
for p in (f, f + '.bak'):
    try: d = json.load(open(p)); break
    except (OSError, ValueError): d = {}
d['agentSessionMode'] = {'claude': 'non-cli'}; json.dump(d, open(f + '.new', 'w'), indent=1); os.replace(f + '.new', f); print(p, len(d))
