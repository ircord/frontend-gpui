//! The generator's own model of the WebIDL it reads: interfaces with their
//! members merged from partial interfaces and mixins, typedefs resolved, and
//! every type reduced to the few shapes the engine converts.

use std::collections::{BTreeMap, BTreeSet};

use weedle::Definition;
use weedle::argument::Argument;
use weedle::attribute::{ExtendedAttribute, ExtendedAttributeList};
use weedle::interface::{
    InterfaceMember, Special, StringifierOrInheritOrStatic, StringifierOrStatic,
};
use weedle::literal::ConstValue;
use weedle::mixin::MixinMember;
use weedle::namespace::NamespaceMember;
use weedle::types::{FloatingPointType, IntegerType, NonAnyType, ReturnType, SingleType, Type};

/// A type as the bindings convert it.
#[derive(Clone, Debug, PartialEq)]
pub enum Ty {
    Undefined,
    Bool,
    /// `byte`, `short`, `long`.
    I32,
    /// `octet`, `unsigned short`, `unsigned long`.
    U32,
    /// `long long`, `float`, `double` and their unsigned or unrestricted
    /// forms: a JavaScript number.
    F64,
    /// `DOMString`, `USVString`, `ByteString` and enumerations.
    String,
    /// A `[LegacyNullToEmptyString] DOMString`: a string, but `null`
    /// becomes `""` instead of `"null"`.
    NullToEmptyString,
    /// An interface that is a `Node` or inherits from one.
    Node(String),
    /// Any other interface.
    Platform(String),
    /// Passed through unconverted: `any`, `object`, unions, dictionaries,
    /// callbacks, promises, buffers, records.
    Value,
    Sequence(Box<Ty>),
    Nullable(Box<Ty>),
}

impl Ty {
    pub fn has_value(&self) -> bool {
        match self {
            Ty::Value => true,
            Ty::Sequence(t) | Ty::Nullable(t) => t.has_value(),
            _ => false,
        }
    }
}

#[derive(Clone, Debug)]
pub struct Arg {
    pub name: String,
    pub ty: Ty,
    pub optional: bool,
    pub variadic: bool,
}

#[derive(Clone, Debug)]
pub enum Member {
    Attribute {
        name: String,
        ty: Ty,
        readonly: bool,
        is_static: bool,
        stringifier: bool,
        /// `[PutForwards=x]`: assigning to this read-only attribute sets
        /// `x` on the object it holds.
        put_forwards: Option<String>,
    },
    Operation {
        name: String,
        args: Vec<Arg>,
        ret: Ty,
        is_static: bool,
        /// Declared more than once: the implementation gets the raw
        /// arguments and tells the overloads apart itself.
        overloaded: bool,
    },
    Const {
        name: String,
        value: f64,
    },
    /// `stringifier;`
    Stringifier,
    /// `getter T name(unsigned long index)`: also answers `object[index]`.
    IndexedGetter {
        operation: String,
    },
    /// `iterable<T>` on an interface with an indexed getter: iterates like
    /// an array.
    ValueIterable,
    /// `iterable<K, V>`: `entries`, `keys`, `values`, `forEach` and
    /// `@@iterator` over the pairs the implementation lists.
    PairIterable,
    /// `getter T (DOMString name)`, named (`namedItem`) or anonymous: also
    /// answers `object.name` for names the object supports.
    NamedGetter {
        operation: Option<String>,
        ret: Ty,
    },
    /// `setter undefined (DOMString name, T value)`, named (`setItem`) or
    /// anonymous: also answers `object.name = value`.
    NamedSetter {
        operation: Option<String>,
        ty: Ty,
    },
    /// `deleter undefined (DOMString name)`, named (`removeItem`) or
    /// anonymous: also answers `delete object.name`.
    NamedDeleter {
        operation: Option<String>,
    },
}

#[derive(Clone, Debug)]
pub struct Interface {
    pub name: String,
    pub parent: Option<String>,
    pub namespace: bool,
    pub global: bool,
    pub constructor: Option<Vec<Arg>>,
    pub constructor_overloaded: bool,
    pub members: Vec<Member>,
    /// What this generator does not support yet, by member, for the report.
    pub skipped: Vec<String>,
    /// `[LegacyFactoryFunction=Name(args)]`: a global `Name` that makes one
    /// of these (`new Image()`).
    pub factories: Vec<(String, Vec<Arg>)>,
    /// `[LegacyOverrideBuiltIns]`: named properties hide the prototype's.
    pub override_builtins: bool,
    /// `[LegacyUnenumerableNamedProperties]`: named properties do not
    /// show in `for…in` and `Object.keys`.
    pub unenumerable_named: bool,
    /// Members marked `[Unscopable]`: listed in the prototype's
    /// `Symbol.unscopables`, so a `with` block does not see them.
    pub unscopable: Vec<String>,
    /// Read-only attributes marked `[LegacyLenientSetter]`: assigning to
    /// them does nothing, even in strict code.
    pub lenient_setters: Vec<String>,
}

#[derive(Default)]
pub struct Model {
    pub interfaces: BTreeMap<String, Interface>,
}

/// An interface as read: name, parent, its extended attributes, members.
type RawInterface<'a> = (
    &'a str,
    Option<&'a str>,
    Option<ExtendedAttributeList<'a>>,
    Vec<InterfaceMember<'a>>,
);

#[derive(Default)]
struct Raw<'a> {
    interfaces: Vec<RawInterface<'a>>,
    partials: Vec<(&'a str, Vec<InterfaceMember<'a>>)>,
    mixins: BTreeMap<&'a str, Vec<MixinMember<'a>>>,
    includes: Vec<(&'a str, &'a str)>,
    namespaces: Vec<(&'a str, Vec<NamespaceMember<'a>>)>,
    typedefs: BTreeMap<&'a str, Type<'a>>,
    enums: BTreeSet<&'a str>,
}

fn has_attr(list: &Option<ExtendedAttributeList<'_>>, name: &str) -> bool {
    list.as_ref().is_some_and(|l| {
        l.body.list.iter().any(|a| match a {
            ExtendedAttribute::NoArgs(n) => n.0.0 == name,
            ExtendedAttribute::Ident(i) => i.lhs_identifier.0 == name,
            ExtendedAttribute::IdentList(i) => i.identifier.0 == name,
            ExtendedAttribute::ArgList(i) => i.identifier.0 == name,
            ExtendedAttribute::NamedArgList(i) => i.lhs_identifier.0 == name,
        })
    })
}

/// The identifier of `[name=value]`, if the list has it.
/// The member extended attributes kept on the interface.
fn note_member_attrs(iface: &mut Interface, name: &str, list: &Option<ExtendedAttributeList<'_>>) {
    if has_attr(list, "Unscopable") && !iface.unscopable.iter().any(|n| n == name) {
        iface.unscopable.push(name.to_string());
    }
    if has_attr(list, "LegacyLenientSetter") {
        iface.lenient_setters.push(name.to_string());
    }
}

fn ident_attr<'a>(list: &Option<ExtendedAttributeList<'a>>, name: &str) -> Option<&'a str> {
    list.as_ref()?.body.list.iter().find_map(|a| match a {
        ExtendedAttribute::Ident(i) if i.lhs_identifier.0 == name => match i.rhs {
            weedle::attribute::IdentifierOrString::Identifier(id) => Some(id.0),
            weedle::attribute::IdentifierOrString::String(s) => Some(s.0),
        },
        _ => None,
    })
}

/// Parse every source (name, text) into one model.
pub fn build(sources: &[(String, String)]) -> Result<Model, String> {
    let texts: Vec<(&String, String)> = sources
        .iter()
        .map(|(name, text)| (name, without_comments(text)))
        .collect();
    let mut defs = Vec::new();
    for (name, text) in &texts {
        // `weedle::parse` panics on what it cannot read; this says where.
        let (rest, parsed) = <weedle::Definitions as weedle::Parse>::parse(text)
            .map_err(|e| format!("{name}: {e:?}"))?;
        if !rest.trim().is_empty() {
            let at: String = rest.trim_start().chars().take(160).collect();
            return Err(format!("{name}: cannot read the WebIDL from here: {at}"));
        }
        defs.push(parsed);
    }
    let mut raw = Raw::default();
    for list in &defs {
        for def in list {
            match def {
                Definition::Interface(i) => raw.interfaces.push((
                    i.identifier.0,
                    i.inheritance.map(|p| p.identifier.0),
                    i.attributes.clone(),
                    i.members.body.clone(),
                )),
                Definition::PartialInterface(i) => {
                    raw.partials.push((i.identifier.0, i.members.body.clone()))
                }
                Definition::InterfaceMixin(m) => raw
                    .mixins
                    .entry(m.identifier.0)
                    .or_default()
                    .extend(m.members.body.clone()),
                Definition::PartialInterfaceMixin(m) => raw
                    .mixins
                    .entry(m.identifier.0)
                    .or_default()
                    .extend(m.members.body.clone()),
                Definition::IncludesStatement(s) => {
                    raw.includes.push((s.lhs_identifier.0, s.rhs_identifier.0))
                }
                Definition::Namespace(n) => raw
                    .namespaces
                    .push((n.identifier.0, n.members.body.clone())),
                Definition::PartialNamespace(n) => raw
                    .namespaces
                    .push((n.identifier.0, n.members.body.clone())),
                Definition::Typedef(t) => {
                    raw.typedefs.insert(t.identifier.0, t.type_.type_.clone());
                }
                Definition::Enum(e) => {
                    raw.enums.insert(e.identifier.0);
                }
                // Dictionaries and callbacks reach the implementation as
                // JavaScript values.
                _ => {}
            }
        }
    }

    let iface_names: BTreeSet<&str> = raw.interfaces.iter().map(|i| i.0).collect();
    let parents: BTreeMap<&str, Option<&str>> = raw.interfaces.iter().map(|i| (i.0, i.1)).collect();
    let is_node = |name: &str| {
        let mut cur = Some(name);
        while let Some(n) = cur {
            if n == "Node" {
                return true;
            }
            cur = parents.get(n).copied().flatten();
        }
        false
    };
    let conv = Conv {
        typedefs: &raw.typedefs,
        enums: &raw.enums,
        interfaces: &iface_names,
        is_node: &is_node,
    };

    let mut model = Model::default();
    for (name, parent, ext, members) in &raw.interfaces {
        if let Some(p) = parent
            && !iface_names.contains(p)
        {
            return Err(format!("{name} inherits from {p}, which no file declares"));
        }
        let mut iface = Interface {
            name: name.to_string(),
            parent: parent.map(str::to_string),
            namespace: false,
            global: has_attr(ext, "Global"),
            constructor: None,
            constructor_overloaded: false,
            members: Vec::new(),
            skipped: Vec::new(),
            factories: Vec::new(),
            override_builtins: has_attr(ext, "LegacyOverrideBuiltIns"),
            unenumerable_named: has_attr(ext, "LegacyUnenumerableNamedProperties"),
            unscopable: Vec::new(),
            lenient_setters: Vec::new(),
        };
        if let Some(list) = ext {
            for a in &list.body.list {
                if let ExtendedAttribute::NamedArgList(f) = a
                    && f.lhs_identifier.0 == "LegacyFactoryFunction"
                {
                    iface
                        .factories
                        .push((f.rhs_identifier.0.to_string(), conv.args(&f.args.body.list)));
                }
            }
        }
        let mut all: Vec<InterfaceMember> = members.clone();
        for (target, more) in &raw.partials {
            if target == name {
                all.extend(more.iter().cloned());
            }
        }
        for m in &all {
            conv.interface_member(&mut iface, m);
        }
        for (target, mixin) in &raw.includes {
            if target == name {
                let Some(members) = raw.mixins.get(mixin) else {
                    return Err(format!("{name} includes {mixin}, which no file declares"));
                };
                for m in members {
                    conv.mixin_member(&mut iface, m);
                }
            }
        }
        mark_overloads(&mut iface);
        model.interfaces.insert(iface.name.clone(), iface);
    }
    for (target, _) in &raw.partials {
        if !iface_names.contains(target) {
            return Err(format!("partial interface {target} has no interface"));
        }
    }
    for (name, members) in &raw.namespaces {
        let entry = model
            .interfaces
            .entry(name.to_string())
            .or_insert_with(|| Interface {
                name: name.to_string(),
                parent: None,
                namespace: true,
                global: false,
                constructor: None,
                constructor_overloaded: false,
                members: Vec::new(),
                skipped: Vec::new(),
                factories: Vec::new(),
                override_builtins: false,
                unenumerable_named: false,
                unscopable: Vec::new(),
                lenient_setters: Vec::new(),
            });
        for m in members {
            match m {
                NamespaceMember::Operation(op) => {
                    let Some(id) = op.identifier else { continue };
                    entry.members.push(Member::Operation {
                        name: id.0.to_string(),
                        args: conv.args(&op.args.body.list),
                        ret: conv.ret(&op.return_type),
                        is_static: true,
                        overloaded: false,
                    });
                }
                NamespaceMember::Attribute(a) => entry.members.push(Member::Attribute {
                    name: a.identifier.0.to_string(),
                    ty: conv.ty(&a.type_.type_),
                    readonly: true,
                    is_static: true,
                    stringifier: false,
                    put_forwards: None,
                }),
            }
        }
        mark_overloads(entry);
    }
    Ok(model)
}

/// The text without `//` comments, which weedle reads only in some places,
/// and with `Exposed=*` (newer than weedle) as `Exposed=Window`.
fn without_comments(text: &str) -> String {
    text.lines()
        .map(|l| match l.find("//") {
            Some(i) => &l[..i],
            None => l,
        })
        .collect::<Vec<_>>()
        .join("\n")
        .replace("Exposed=*", "Exposed=Window")
}

fn mark_overloads(iface: &mut Interface) {
    let mut seen: BTreeMap<(String, bool), usize> = BTreeMap::new();
    for m in &iface.members {
        if let Member::Operation {
            name, is_static, ..
        } = m
        {
            *seen.entry((name.clone(), *is_static)).or_default() += 1;
        }
    }
    let mut kept = BTreeSet::new();
    iface.members.retain_mut(|m| {
        if let Member::Operation {
            name,
            is_static,
            overloaded,
            ..
        } = m
        {
            let key = (name.clone(), *is_static);
            if seen[&key] > 1 {
                *overloaded = true;
                return kept.insert(key);
            }
        }
        true
    });
}

struct Conv<'a, 'b> {
    typedefs: &'b BTreeMap<&'a str, Type<'a>>,
    enums: &'b BTreeSet<&'a str>,
    interfaces: &'b BTreeSet<&'a str>,
    is_node: &'b dyn Fn(&str) -> bool,
}

impl Conv<'_, '_> {
    fn interface_member(&self, iface: &mut Interface, m: &InterfaceMember<'_>) {
        match m {
            InterfaceMember::Const(c) => iface.members.push(Member::Const {
                name: c.identifier.0.to_string(),
                value: const_value(&c.const_value),
            }),
            InterfaceMember::Attribute(a) => {
                note_member_attrs(iface, a.identifier.0, &a.attributes);
                iface.members.push(Member::Attribute {
                    name: a.identifier.0.to_string(),
                    ty: self.attributed(&a.type_),
                    readonly: a.readonly.is_some(),
                    is_static: matches!(a.modifier, Some(StringifierOrInheritOrStatic::Static(_))),
                    stringifier: matches!(
                        a.modifier,
                        Some(StringifierOrInheritOrStatic::Stringifier(_))
                    ),
                    put_forwards: ident_attr(&a.attributes, "PutForwards").map(str::to_string),
                })
            }
            InterfaceMember::Constructor(c) => {
                if iface.constructor.is_some() {
                    iface.constructor_overloaded = true;
                }
                iface.constructor = Some(self.args(&c.args.body.list));
            }
            InterfaceMember::Operation(op) => {
                if let Some(id) = op.identifier {
                    note_member_attrs(iface, id.0, &op.attributes);
                }
                let ret = self.ret(&op.return_type);
                let args = self.args(&op.args.body.list);
                let is_static = matches!(op.modifier, Some(StringifierOrStatic::Static(_)));
                match (op.special, op.identifier) {
                    (Some(Special::Getter(_)), Some(id))
                        if args.len() == 1 && matches!(args[0].ty, Ty::U32) =>
                    {
                        iface.members.push(Member::IndexedGetter {
                            operation: id.0.to_string(),
                        });
                        iface.members.push(Member::Operation {
                            name: id.0.to_string(),
                            args,
                            ret,
                            is_static,
                            overloaded: false,
                        });
                    }
                    (Some(Special::Getter(_)), id)
                        if args.len() == 1 && matches!(args[0].ty, Ty::String) =>
                    {
                        iface.members.push(Member::NamedGetter {
                            operation: id.map(|i| i.0.to_string()),
                            ret: ret.clone(),
                        });
                        if let Some(id) = id {
                            iface.members.push(Member::Operation {
                                name: id.0.to_string(),
                                args,
                                ret,
                                is_static,
                                overloaded: false,
                            });
                        }
                    }
                    (Some(Special::Setter(_)), id)
                        if args.len() == 2 && matches!(args[0].ty, Ty::String) =>
                    {
                        iface.members.push(Member::NamedSetter {
                            operation: id.map(|i| i.0.to_string()),
                            ty: args[1].ty.clone(),
                        });
                        if let Some(id) = id {
                            iface.members.push(Member::Operation {
                                name: id.0.to_string(),
                                args,
                                ret,
                                is_static,
                                overloaded: false,
                            });
                        }
                    }
                    (Some(Special::Deleter(_)), id)
                        if args.len() == 1 && matches!(args[0].ty, Ty::String) =>
                    {
                        iface.members.push(Member::NamedDeleter {
                            operation: id.map(|i| i.0.to_string()),
                        });
                        if let Some(id) = id {
                            iface.members.push(Member::Operation {
                                name: id.0.to_string(),
                                args,
                                ret,
                                is_static,
                                overloaded: false,
                            });
                        }
                    }
                    (Some(_), Some(id)) => {
                        // Other special operations: the regular operation
                        // is bound, the special form is not.
                        iface.skipped.push(format!("{} (special)", id.0));
                        iface.members.push(Member::Operation {
                            name: id.0.to_string(),
                            args,
                            ret,
                            is_static,
                            overloaded: false,
                        });
                    }
                    (Some(_), None) => iface.skipped.push("anonymous special operation".into()),
                    (None, Some(id)) => iface.members.push(Member::Operation {
                        name: id.0.to_string(),
                        args,
                        ret,
                        is_static,
                        overloaded: false,
                    }),
                    (None, None) => {}
                }
            }
            InterfaceMember::Stringifier(_) => iface.members.push(Member::Stringifier),
            InterfaceMember::Iterable(weedle::interface::IterableInterfaceMember::Double(_)) => {
                iface.members.push(Member::PairIterable)
            }
            InterfaceMember::Iterable(_) => iface.members.push(Member::ValueIterable),
            InterfaceMember::AsyncIterable(_) => iface.skipped.push("async iterable".into()),
            InterfaceMember::Maplike(_) => iface.skipped.push("maplike".into()),
            InterfaceMember::Setlike(_) => iface.skipped.push("setlike".into()),
        }
    }

    fn mixin_member(&self, iface: &mut Interface, m: &MixinMember<'_>) {
        match m {
            MixinMember::Const(c) => iface.members.push(Member::Const {
                name: c.identifier.0.to_string(),
                value: const_value(&c.const_value),
            }),
            MixinMember::Operation(op) => {
                if let Some(id) = op.identifier {
                    note_member_attrs(iface, id.0, &op.attributes);
                    iface.members.push(Member::Operation {
                        name: id.0.to_string(),
                        args: self.args(&op.args.body.list),
                        ret: self.ret(&op.return_type),
                        is_static: false,
                        overloaded: false,
                    });
                }
            }
            MixinMember::Attribute(a) => {
                note_member_attrs(iface, a.identifier.0, &a.attributes);
                iface.members.push(Member::Attribute {
                    name: a.identifier.0.to_string(),
                    ty: self.attributed(&a.type_),
                    readonly: a.readonly.is_some(),
                    is_static: false,
                    stringifier: a.stringifier.is_some(),
                    put_forwards: ident_attr(&a.attributes, "PutForwards").map(str::to_string),
                })
            }
            MixinMember::Stringifier(_) => iface.members.push(Member::Stringifier),
        }
    }

    fn args(&self, list: &[Argument<'_>]) -> Vec<Arg> {
        list.iter()
            .map(|a| match a {
                Argument::Single(s) => Arg {
                    name: s.identifier.0.to_string(),
                    ty: self.attributed(&s.type_),
                    optional: s.optional.is_some(),
                    variadic: false,
                },
                Argument::Variadic(v) => Arg {
                    name: v.identifier.0.to_string(),
                    ty: self.ty(&v.type_),
                    optional: true,
                    variadic: true,
                },
            })
            .collect()
    }

    fn ret(&self, r: &ReturnType<'_>) -> Ty {
        match r {
            ReturnType::Undefined(_) => Ty::Undefined,
            ReturnType::Type(t) => self.ty(t),
        }
    }

    /// A type with its extended attributes: only
    /// `[LegacyNullToEmptyString]` changes the conversion.
    fn attributed(&self, t: &weedle::types::AttributedType<'_>) -> Ty {
        let ty = self.ty(&t.type_);
        if matches!(ty, Ty::String) && has_attr(&t.attributes, "LegacyNullToEmptyString") {
            Ty::NullToEmptyString
        } else {
            ty
        }
    }

    fn ty(&self, t: &Type<'_>) -> Ty {
        match t {
            Type::Single(SingleType::Any(_)) => Ty::Value,
            Type::Single(SingleType::NonAny(n)) => self.non_any(n),
            Type::Union(u) => nullable(Ty::Value, u.q_mark.is_some()),
        }
    }

    fn non_any(&self, n: &NonAnyType<'_>) -> Ty {
        match n {
            NonAnyType::Integer(i) => nullable(
                match i.type_ {
                    IntegerType::LongLong(_) => Ty::F64,
                    IntegerType::Long(l) if l.unsigned.is_some() => Ty::U32,
                    IntegerType::Short(s) if s.unsigned.is_some() => Ty::U32,
                    IntegerType::Long(_) | IntegerType::Short(_) => Ty::I32,
                },
                i.q_mark.is_some(),
            ),
            NonAnyType::FloatingPoint(f) => nullable(
                match f.type_ {
                    FloatingPointType::Float(_) | FloatingPointType::Double(_) => Ty::F64,
                },
                f.q_mark.is_some(),
            ),
            NonAnyType::Boolean(b) => nullable(Ty::Bool, b.q_mark.is_some()),
            NonAnyType::Byte(b) => nullable(Ty::I32, b.q_mark.is_some()),
            NonAnyType::Octet(b) => nullable(Ty::U32, b.q_mark.is_some()),
            NonAnyType::ByteString(s) => nullable(Ty::String, s.q_mark.is_some()),
            NonAnyType::DOMString(s) => nullable(Ty::String, s.q_mark.is_some()),
            NonAnyType::USVString(s) => nullable(Ty::String, s.q_mark.is_some()),
            NonAnyType::Sequence(s) => nullable(
                match self.ty(&s.type_.generics.body) {
                    // A sequence of JavaScript values stays one value.
                    Ty::Value => Ty::Value,
                    inner => Ty::Sequence(Box::new(inner)),
                },
                s.q_mark.is_some(),
            ),
            NonAnyType::FrozenArrayType(s) => nullable(Ty::Value, s.q_mark.is_some()),
            NonAnyType::Identifier(id) => {
                let name = id.type_.0;
                let q = id.q_mark.is_some();
                if let Some(t) = self.typedefs.get(name) {
                    let inner = self.ty(t);
                    return if q { nullable(inner, true) } else { inner };
                }
                if self.enums.contains(name) {
                    return nullable(Ty::String, q);
                }
                if self.interfaces.contains(name) {
                    return nullable(
                        if (self.is_node)(name) {
                            Ty::Node(name.to_string())
                        } else {
                            Ty::Platform(name.to_string())
                        },
                        q,
                    );
                }
                nullable(Ty::Value, q)
            }
            // Promises, objects, symbols, buffers, records.
            _ => Ty::Value,
        }
    }
}

fn nullable(t: Ty, q: bool) -> Ty {
    if q && t != Ty::Value {
        Ty::Nullable(Box::new(t))
    } else {
        t
    }
}

fn const_value(v: &ConstValue<'_>) -> f64 {
    match v {
        ConstValue::Boolean(b) => {
            if b.0 {
                1.0
            } else {
                0.0
            }
        }
        ConstValue::Float(f) => match f {
            weedle::literal::FloatLit::Value(v) => v.0.parse().unwrap_or(0.0),
            weedle::literal::FloatLit::NegInfinity(_) => f64::NEG_INFINITY,
            weedle::literal::FloatLit::Infinity(_) => f64::INFINITY,
            weedle::literal::FloatLit::NaN(_) => f64::NAN,
        },
        ConstValue::Integer(i) => match i {
            weedle::literal::IntegerLit::Dec(d) => d.0.parse().unwrap_or(0.0),
            weedle::literal::IntegerLit::Hex(h) => {
                let s = h.0.trim_start_matches('-');
                let v = i64::from_str_radix(s.trim_start_matches("0x").trim_start_matches("0X"), 16)
                    .unwrap_or(0) as f64;
                if h.0.starts_with('-') { -v } else { v }
            }
            weedle::literal::IntegerLit::Oct(o) => i64::from_str_radix(o.0, 8).unwrap_or(0) as f64,
        },
        ConstValue::Null(_) => 0.0,
    }
}
