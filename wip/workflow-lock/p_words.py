import re,subprocess
files=subprocess.run("grep -rlE 'closed or the( |\\b)' crates --include='*.rs' --include='*.json'",shell=True,capture_output=True,text=True).stdout.split()
n=0
for p in files:
    s=open(p).read()
    t,k=re.subn(r'(was closed) or the((?: |\s*\\\n\s*))(computer was asleep)',r'\1 or locked, or the\2\3',s)
    t,k2=re.subn(r'(was)(\s*\\\n\s*)(closed) or the (computer was asleep)',r'\1\2\3 or locked, or the \4',t)
    # word order broken over lines elsewhere
    if k+k2:
        open(p,'w').write(t); n+=k+k2; print(p,k+k2)
print(n)
