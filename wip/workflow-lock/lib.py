def sub(p,pairs):
    s=open(p).read()
    for a,b,*n in pairs:
        want=n[0] if n else 1
        assert s.count(a)==want,(p,s.count(a),a[:120])
        s=s.replace(a,b)
    open(p,'w').write(s)
