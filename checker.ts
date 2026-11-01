type Type = { tag: 'var'; name: string } | { tag: 'con'; name: string, args: Type[] }
type Scheme = { vars: string[]; type: Type }
type Subst = Map<string, Type>

const fn = (a: Type, b: Type): Type => ({ tag: 'con', name: '->', args: [a, b] })
let n = 0
const fresh = (): Type => ({ tag: 'var', name: `t${n++}` })

function apply(s: Subst, t: Type): Type {
  if (t.tag === 'var') return s.has(t.name) ? apply(s, s.get(t.name)!) : t;
  return {
    ...t, args: t.args.map(a => apply
      (s, a)
    )
  }
}

const occurs = (v: string, t: Type): boolean =>
  t.tag === 'var' ? t.name === v : t.args.some(a => occurs(v, a))

function unify(a: Type, b: Type, s: Subst): void {
  a = apply(s, a)
  b = apply(s, b)
  if (a.tag === 'var') {
    if (b.tag === 'var' && b.name === a.name) return
    if (occurs(a.name, b)) throw new Error('Infinite types')
    s.set(a.name, b)
    return
  }
  if (b.tag === 'var') return unify(b, a, s)
  if (a.name !== b.name || a.args.length !== b.args.length)
    throw new Error(`Type mismatch: ${a.name} and ${b.name
      }`)
  a.args.map((x, i) => unify(x, b.args[i], s))
}
