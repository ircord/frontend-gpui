//! What the generated bindings call: receivers, argument conversion,
//! wrappers and errors.
//!
//! Every object a binding hands to script is a wrapper made from its
//! interface's template with two internal fields: the interface id of what
//! it wraps (the most derived one) and the id of the thing itself, a
//! [`NodeId`] for nodes, a realm for a window, a [`PlatformRef`] id for
//! everything else. A node or object has one wrapper per realm, kept in the
//! realm, so `a.firstChild === a.firstChild`.

use std::cell::Cell;
use std::rc::Rc;

use crate::bindings::generated as idl;
pub use crate::dom::NodeId;
pub use crate::host::RealmId;
use crate::host::{Host, WrapKey, Wrapper};

pub type Scope<'s, 'i> = v8::PinScope<'s, 'i>;
pub type Value<'s> = v8::Local<'s, v8::Value>;
pub type Args<'s> = v8::FunctionCallbackArguments<'s>;
pub type Result<T> = std::result::Result<T, Error>;

pub const INTERNAL_FIELDS: usize = 2;

/// A platform object that is not a node: its most derived interface and
/// its id in the host's object table.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct PlatformRef {
    pub iface: u16,
    pub id: u32,
}

#[derive(Debug)]
pub enum Error {
    Type(String),
    Range(String),
    /// A `DOMException` of the given name (`"NotFoundError"`…).
    Dom(&'static str, String),
    /// Script already threw; the exception is pending.
    Thrown,
    /// The member is declared but has no implementation yet.
    Unimplemented(&'static str),
}

thread_local! {
    static CONSTRUCTING: Cell<bool> = const { Cell::new(false) };
}

/// True while the engine itself makes a wrapper, so the interface's
/// constructor lets it through instead of running.
pub fn constructing_wrapper() -> bool {
    CONSTRUCTING.with(|c| c.get())
}

pub fn host(scope: &v8::Isolate) -> Rc<Host> {
    scope
        .get_slot::<Rc<Host>>()
        .expect("the page's host is in the isolate")
        .clone()
}

pub fn name<'s>(scope: &v8::PinScope<'s, '_, ()>, s: &str) -> v8::Local<'s, v8::String> {
    v8::String::new_from_utf8(scope, s.as_bytes(), v8::NewStringType::Internalized)
        .expect("a short string")
}

pub fn string<'s>(scope: &v8::PinScope<'s, '_, ()>, s: &str) -> v8::Local<'s, v8::String> {
    v8::String::new(scope, s).unwrap_or_else(|| v8::String::empty(scope))
}

pub fn throw(scope: &mut Scope<'_, '_>, e: Error) {
    let exception = match e {
        Error::Thrown => return,
        Error::Type(m) => {
            let m = string(scope, &m);
            v8::Exception::type_error(scope, m)
        }
        Error::Range(m) => {
            let m = string(scope, &m);
            v8::Exception::range_error(scope, m)
        }
        Error::Unimplemented(what) => {
            host(scope).diagnostics.borrow_mut().unimplemented(what);
            let m = string(scope, &format!("{what} is not implemented by this engine"));
            v8::Exception::type_error(scope, m)
        }
        Error::Dom(kind, m) => dom_exception(scope, kind, &m),
    };
    scope.throw_exception(exception);
}

/// A promise already settled with `value`: fulfilled, or rejected when
/// `reject`.
pub fn settled<'s>(scope: &mut Scope<'s, '_>, value: Value<'s>, reject: bool) -> Result<Value<'s>> {
    let resolver = v8::PromiseResolver::new(scope).ok_or(Error::Thrown)?;
    if reject {
        resolver.reject(scope, value);
    } else {
        resolver.resolve(scope, value);
    }
    Ok(resolver.get_promise(scope).into())
}

/// A promise rejected with a `TypeError` saying `message`.
pub fn rejected_type_error<'s>(scope: &mut Scope<'s, '_>, message: &str) -> Result<Value<'s>> {
    let msg = string(scope, message);
    let e = v8::Exception::type_error(scope, msg);
    settled(scope, e, true)
}

/// A `DOMException` when the realm has the interface, else an `Error`
/// with the name set.
pub fn dom_exception<'s>(scope: &mut Scope<'s, '_>, kind: &str, message: &str) -> Value<'s> {
    // The realm's own constructor, from its template: never whatever page
    // script has put at `window.DOMException`.
    let msg = string(scope, message);
    let template = {
        let host = host(scope);
        let templates = host.templates.borrow();
        templates
            .get(crate::bindings::generated::iface::DOMException as usize)
            .map(|t| v8::Local::new(scope, t))
    };
    if let Some(ctor) = template.and_then(|t| t.get_function(scope)) {
        let kind_s = string(scope, kind);
        if let Some(e) = ctor.new_instance(scope, &[msg.into(), kind_s.into()]) {
            return e.into();
        }
    }
    let e = v8::Exception::error(scope, msg);
    if let Ok(obj) = v8::Local::<v8::Object>::try_from(e) {
        let k = name(scope, "name");
        let v = string(scope, kind);
        obj.set(scope, k.into(), v.into());
    }
    e
}

pub fn finish<'s>(
    scope: &mut Scope<'s, '_>,
    result: Result<Value<'s>>,
    mut rv: v8::ReturnValue<'s, v8::Value>,
) {
    match result {
        Ok(v) => rv.set(v),
        Err(e) => throw(scope, e),
    }
    // What the call changed in the tree goes to the mutation observers
    // now, while the tree is as the change left it.
    crate::bindings::mutation_observer::after_call(scope);
}

/// An indexed getter's answer.
/// Record what an error says about the engine without throwing it: an
/// interceptor that declines a property must not throw, yet a member the
/// engine lacks is still counted.
pub fn noted(scope: &mut Scope<'_, '_>, e: &Error) {
    if let Error::Unimplemented(what) = e {
        host(scope).diagnostics.borrow_mut().unimplemented(what);
    }
}

/// An indexed write the object refuses: intercepted and failed, so V8
/// ignores it, or throws a `TypeError` where the language says to (strict
/// code, `Object.defineProperty`).
pub fn refuse_index(mut rv: v8::ReturnValue<v8::Boolean>) -> v8::Intercepted {
    rv.set_bool(false);
    v8::Intercepted::kYes
}

/// Put `Symbol.unscopables` on the prototype of the interface `t` makes:
/// a null-prototype object with each name set to true.
pub fn unscopables(scope: &mut Scope<'_, '_>, t: v8::Local<v8::FunctionTemplate>, names: &[&str]) {
    let Some(f) = t.get_function(scope) else {
        return;
    };
    let pk = name(scope, "prototype");
    let Some(proto) = f.get(scope, pk.into()).and_then(|p| p.to_object(scope)) else {
        return;
    };
    let keys: Vec<v8::Local<v8::Name>> = names.iter().map(|n| name(scope, n).into()).collect();
    let values: Vec<v8::Local<v8::Value>> = names
        .iter()
        .map(|_| v8::Boolean::new(scope, true).into())
        .collect();
    let null = v8::null(scope).into();
    let list = v8::Object::with_prototype_and_properties(scope, null, &keys, &values);
    let key = v8::Symbol::get_unscopables(scope);
    proto.define_own_property(
        scope,
        key.into(),
        list.into(),
        v8::PropertyAttribute::READ_ONLY | v8::PropertyAttribute::DONT_ENUM,
    );
}

pub fn intercepted<'s>(
    scope: &mut Scope<'s, '_>,
    result: Result<Value<'s>>,
    mut rv: v8::ReturnValue<v8::Value>,
) -> v8::Intercepted {
    match result {
        Ok(v) => {
            rv.set(v);
            v8::Intercepted::kYes
        }
        Err(e) => {
            throw(scope, e);
            v8::Intercepted::kYes
        }
    }
}

/// A named setter's or deleter's answer: handled, or the error thrown.
pub fn intercepted_unit(scope: &mut Scope<'_, '_>, result: Result<()>) -> v8::Intercepted {
    if let Err(e) = result {
        throw(scope, e);
    }
    v8::Intercepted::kYes
}

/// `@@iterator` from `Array.prototype.values`, for interfaces with an
/// indexed getter and a length but no `iterable<>` (`HTMLCollection`).
pub fn array_iterator(scope: &mut v8::PinScope<'_, '_, ()>, proto: v8::Local<v8::ObjectTemplate>) {
    let iter = v8::Symbol::get_iterator(scope);
    proto.set_intrinsic_data_property(
        iter.into(),
        v8::Intrinsic::ArrayProtoValues,
        v8::PropertyAttribute::DONT_ENUM,
    );
}

/// `forEach`, `keys`, `values`, `entries` and iteration taken from
/// `Array.prototype`, for interfaces with an indexed getter and a length.
pub fn array_like_iteration(
    scope: &mut v8::PinScope<'_, '_, ()>,
    proto: v8::Local<v8::ObjectTemplate>,
) {
    let attr = || v8::PropertyAttribute::DONT_ENUM;
    array_iterator(scope, proto);
    for (key, intrinsic) in [
        ("forEach", v8::Intrinsic::ArrayProtoForEach),
        ("keys", v8::Intrinsic::ArrayProtoKeys),
        ("values", v8::Intrinsic::ArrayProtoValues),
        ("entries", v8::Intrinsic::ArrayProtoEntries),
    ] {
        let k = v8::String::new_from_utf8(scope, key.as_bytes(), v8::NewStringType::Internalized)
            .unwrap();
        proto.set_intrinsic_data_property(k.into(), intrinsic, attr());
    }
}

/// What a pair iterator (`iterable<K, V>`) yields.
#[derive(Clone, Copy)]
pub enum PairKind {
    Entries,
    Keys,
    Values,
}

/// An iterator over `pairs`, as `entries()`, `keys()` or `values()`
/// return it: an array iterator over a snapshot taken now.
pub fn pair_iterator<'s>(
    scope: &mut Scope<'s, '_>,
    pairs: Vec<(Value<'s>, Value<'s>)>,
    kind: PairKind,
) -> Result<Value<'s>> {
    let items: Vec<Value<'s>> = pairs
        .into_iter()
        .map(|(k, v)| match kind {
            PairKind::Entries => v8::Array::new_with_elements(scope, &[k, v]).into(),
            PairKind::Keys => k,
            PairKind::Values => v,
        })
        .collect();
    let array = v8::Array::new_with_elements(scope, &items);
    let key = v8::Symbol::get_iterator(scope);
    let f = array.get(scope, key.into()).ok_or(Error::Thrown)?;
    let f = v8::Local::<v8::Function>::try_from(f).map_err(|_| Error::Thrown)?;
    f.call(scope, array.into(), &[]).ok_or(Error::Thrown)
}

/// `forEach(callback, thisArg)` over `pairs`: `callback(value, key, this)`.
pub fn pair_for_each<'s>(
    scope: &mut Scope<'s, '_>,
    args: &Args<'s>,
    pairs: Vec<(Value<'s>, Value<'s>)>,
) -> Result<Value<'s>> {
    let callback = v8::Local::<v8::Function>::try_from(args.get(0)).map_err(|_| {
        Error::Type("Failed to execute 'forEach': parameter 1 is not of type 'Function'.".into())
    })?;
    let this_arg = args.get(1);
    let me: Value<'s> = args.this().into();
    for (k, v) in pairs {
        callback
            .call(scope, this_arg, &[v, k, me])
            .ok_or(Error::Thrown)?;
    }
    Ok(v8::undefined(scope).into())
}

pub fn require_args(args: &Args<'_>, n: usize, ctx: &str) -> Result<()> {
    let have = args.length().max(0) as usize;
    if have < n {
        let (iface, member) = ctx.split_once('.').unwrap_or((ctx, ""));
        return Err(Error::Type(format!(
            "Failed to execute '{member}' on '{iface}': {n} argument{} required, but only {have} present.",
            if n == 1 { "" } else { "s" }
        )));
    }
    Ok(())
}

// Receivers.

/// The two internal fields of a wrapper.
pub fn fields(scope: &mut Scope<'_, '_>, obj: v8::Local<v8::Object>) -> Option<(u16, u32)> {
    if obj.internal_field_count() < INTERNAL_FIELDS {
        return None;
    }
    let a = obj.get_internal_field(scope, 0)?;
    let b = obj.get_internal_field(scope, 1)?;
    let a = v8::Local::<v8::Value>::try_from(a).ok()?;
    let b = v8::Local::<v8::Value>::try_from(b).ok()?;
    if !a.is_uint32() || !b.is_uint32() {
        return None;
    }
    Some((a.uint32_value(scope)? as u16, b.uint32_value(scope)?))
}

pub fn set_fields(scope: &mut Scope<'_, '_>, obj: v8::Local<v8::Object>, iface: u16, id: u32) {
    let a = v8::Integer::new_from_unsigned(scope, iface as u32);
    let b = v8::Integer::new_from_unsigned(scope, id);
    obj.set_internal_field(0, a.into());
    obj.set_internal_field(1, b.into());
}

pub fn inherits(mut iface: u16, ancestor: u16) -> bool {
    loop {
        if iface == ancestor {
            return true;
        }
        match idl::PARENTS.get(iface as usize).copied().flatten() {
            Some(p) => iface = p,
            None => return false,
        }
    }
}

fn illegal(ctx: &str) -> Error {
    let (iface, member) = ctx.split_once('.').unwrap_or((ctx, ""));
    Error::Type(format!(
        "Failed to execute '{member}' on '{iface}': Illegal invocation"
    ))
}

pub fn this_realm(scope: &mut Scope<'_, '_>) -> RealmId {
    current_realm(scope)
}

pub fn current_realm(scope: &mut Scope<'_, '_>) -> RealmId {
    let ctx = scope.get_current_context();
    *ctx.get_slot::<RealmId>().expect("every context is a realm")
}

pub fn this_node(
    scope: &mut Scope<'_, '_>,
    obj: v8::Local<v8::Object>,
    iface: u16,
    ctx: &str,
) -> Result<NodeId> {
    match fields(scope, obj) {
        Some((i, id)) if idl::IS_NODE[i as usize] && inherits(i, iface) => Ok(NodeId(id)),
        _ => Err(illegal(ctx)),
    }
}

pub fn this_platform(
    scope: &mut Scope<'_, '_>,
    obj: v8::Local<v8::Object>,
    iface: u16,
    ctx: &str,
) -> Result<PlatformRef> {
    match fields(scope, obj) {
        Some((i, id)) if inherits(i, iface) => Ok(PlatformRef { iface: i, id }),
        _ => Err(illegal(ctx)),
    }
}

// Arguments.

pub fn to_bool(scope: &mut Scope<'_, '_>, v: Value<'_>) -> bool {
    v.boolean_value(scope)
}

pub fn to_f64(scope: &mut Scope<'_, '_>, v: Value<'_>) -> Result<f64> {
    v.number_value(scope).ok_or(Error::Thrown)
}

pub fn to_i32(scope: &mut Scope<'_, '_>, v: Value<'_>) -> Result<i32> {
    v.int32_value(scope).ok_or(Error::Thrown)
}

pub fn to_u32(scope: &mut Scope<'_, '_>, v: Value<'_>) -> Result<u32> {
    v.uint32_value(scope).ok_or(Error::Thrown)
}

pub fn to_string(scope: &mut Scope<'_, '_>, v: Value<'_>) -> Result<String> {
    if v.is_symbol() {
        return Err(Error::Type(
            "Cannot convert a Symbol value to a string".into(),
        ));
    }
    let s = v.to_string(scope).ok_or(Error::Thrown)?;
    Ok(s.to_rust_string_lossy(scope))
}

/// `[LegacyNullToEmptyString] DOMString`: `null` is `""`.
pub fn to_string_null_empty(scope: &mut Scope<'_, '_>, v: Value<'_>) -> Result<String> {
    if v.is_null() {
        return Ok(String::new());
    }
    to_string(scope, v)
}

pub fn to_node(scope: &mut Scope<'_, '_>, v: Value<'_>, iface: u16, ctx: &str) -> Result<NodeId> {
    let not = || {
        Error::Type(format!(
            "{ctx}: parameter is not of type '{}'.",
            idl::NAMES[iface as usize]
        ))
    };
    let obj = v8::Local::<v8::Object>::try_from(v).map_err(|_| not())?;
    match fields(scope, obj) {
        Some((i, id)) if idl::IS_NODE[i as usize] && inherits(i, iface) => Ok(NodeId(id)),
        _ => Err(not()),
    }
}

pub fn to_platform(
    scope: &mut Scope<'_, '_>,
    v: Value<'_>,
    iface: u16,
    ctx: &str,
) -> Result<PlatformRef> {
    let not = || {
        Error::Type(format!(
            "{ctx}: parameter is not of type '{}'.",
            idl::NAMES[iface as usize]
        ))
    };
    let obj = v8::Local::<v8::Object>::try_from(v).map_err(|_| not())?;
    match fields(scope, obj) {
        Some((i, id)) if inherits(i, iface) => Ok(PlatformRef { iface: i, id }),
        _ => Err(not()),
    }
}

pub fn to_sequence<'s, T>(
    scope: &mut Scope<'s, '_>,
    v: Value<'s>,
    ctx: &str,
    mut each: impl FnMut(&mut Scope<'s, '_>, Value<'s>) -> Result<T>,
) -> Result<Vec<T>> {
    let obj = v8::Local::<v8::Object>::try_from(v)
        .map_err(|_| Error::Type(format!("{ctx}: the value is not a sequence")))?;
    let k = name(scope, "length");
    let len = obj
        .get(scope, k.into())
        .ok_or(Error::Thrown)?
        .uint32_value(scope)
        .ok_or(Error::Thrown)?;
    let mut out = Vec::with_capacity(len.min(4096) as usize);
    for i in 0..len {
        let item = obj.get_index(scope, i).ok_or(Error::Thrown)?;
        out.push(each(scope, item)?);
    }
    Ok(out)
}

// Results.

pub trait ToJs {
    fn to_js<'s>(self, scope: &mut Scope<'s, '_>) -> Result<Value<'s>>;
}

impl ToJs for () {
    fn to_js<'s>(self, scope: &mut Scope<'s, '_>) -> Result<Value<'s>> {
        Ok(v8::undefined(scope).into())
    }
}

impl ToJs for bool {
    fn to_js<'s>(self, scope: &mut Scope<'s, '_>) -> Result<Value<'s>> {
        Ok(v8::Boolean::new(scope, self).into())
    }
}

impl ToJs for i32 {
    fn to_js<'s>(self, scope: &mut Scope<'s, '_>) -> Result<Value<'s>> {
        Ok(v8::Integer::new(scope, self).into())
    }
}

impl ToJs for u32 {
    fn to_js<'s>(self, scope: &mut Scope<'s, '_>) -> Result<Value<'s>> {
        Ok(v8::Integer::new_from_unsigned(scope, self).into())
    }
}

impl ToJs for f64 {
    fn to_js<'s>(self, scope: &mut Scope<'s, '_>) -> Result<Value<'s>> {
        Ok(v8::Number::new(scope, self).into())
    }
}

impl ToJs for String {
    fn to_js<'s>(self, scope: &mut Scope<'s, '_>) -> Result<Value<'s>> {
        Ok(string(scope, &self).into())
    }
}

impl ToJs for &str {
    fn to_js<'s>(self, scope: &mut Scope<'s, '_>) -> Result<Value<'s>> {
        Ok(string(scope, self).into())
    }
}

impl<'v> ToJs for v8::Local<'v, v8::Value> {
    fn to_js<'s>(self, scope: &mut Scope<'s, '_>) -> Result<Value<'s>> {
        Ok(v8::Local::new(scope, self))
    }
}

impl<T: ToJs> ToJs for Option<T> {
    fn to_js<'s>(self, scope: &mut Scope<'s, '_>) -> Result<Value<'s>> {
        match self {
            Some(v) => v.to_js(scope),
            None => Ok(v8::null(scope).into()),
        }
    }
}

impl<T: ToJs> ToJs for Vec<T> {
    fn to_js<'s>(self, scope: &mut Scope<'s, '_>) -> Result<Value<'s>> {
        let mut items = Vec::with_capacity(self.len());
        for v in self {
            items.push(v.to_js(scope)?);
        }
        Ok(v8::Array::new_with_elements(scope, &items).into())
    }
}

impl ToJs for NodeId {
    fn to_js<'s>(self, scope: &mut Scope<'s, '_>) -> Result<Value<'s>> {
        Ok(wrap_node(scope, self)?.into())
    }
}

impl ToJs for PlatformRef {
    fn to_js<'s>(self, scope: &mut Scope<'s, '_>) -> Result<Value<'s>> {
        Ok(wrap_platform(scope, self)?.into())
    }
}

impl ToJs for RealmId {
    fn to_js<'s>(self, scope: &mut Scope<'s, '_>) -> Result<Value<'s>> {
        let host = host(scope);
        let realms = host.realms.borrow();
        let realm = realms.get(self.0 as usize).ok_or(Error::Thrown)?;
        Ok(v8::Local::new(scope, &realm.window).into())
    }
}

/// Make a wrapper of interface `iface` in the current realm.
fn new_wrapper<'s>(
    scope: &mut Scope<'s, '_>,
    iface: u16,
    id: u32,
) -> Result<v8::Local<'s, v8::Object>> {
    let host = host(scope);
    let template = {
        let templates = host.templates.borrow();
        v8::Local::new(scope, &templates[iface as usize])
    };
    let f = template.get_function(scope).ok_or(Error::Thrown)?;
    CONSTRUCTING.with(|c| c.set(true));
    let obj = f.new_instance(scope, &[]);
    CONSTRUCTING.with(|c| c.set(false));
    let obj = obj.ok_or(Error::Thrown)?;
    set_fields(scope, obj, iface, id);
    Ok(obj)
}

fn cached<'s>(
    scope: &mut Scope<'s, '_>,
    host: &Host,
    realm: RealmId,
    key: WrapKey,
) -> Option<v8::Local<'s, v8::Object>> {
    let realms = host.realms.borrow();
    realms
        .get(realm.0 as usize)
        .and_then(|r| r.wrappers.get(&key))
        .and_then(|w| w.get(scope))
}

/// Keep a platform object's wrapper weakly; when V8 collects it, the
/// object is freed at the next [`Host::sweep`].
fn keep_weak(
    scope: &mut Scope<'_, '_>,
    host: &Host,
    realm: RealmId,
    id: u32,
    obj: v8::Local<v8::Object>,
) {
    let collected = host.collected.clone();
    let weak = v8::Weak::with_finalizer(
        scope,
        obj,
        Box::new(move |_| {
            if let Ok(mut c) = collected.try_borrow_mut() {
                c.push((realm, id));
            }
        }),
    );
    host.realms.borrow_mut()[realm.0 as usize]
        .wrappers
        .insert(WrapKey::Object(id), Wrapper::Weak(weak));
}

/// Make the wrapper in `realm`, entering its context when it is not the
/// current one.
fn make_in<'s>(
    scope: &mut Scope<'s, '_>,
    host: &Host,
    realm: RealmId,
    iface: u16,
    id: u32,
) -> Result<v8::Local<'s, v8::Object>> {
    if current_realm(scope) == realm {
        return new_wrapper(scope, iface, id);
    }
    let ctx = {
        let realms = host.realms.borrow();
        v8::Local::new(scope, &realms[realm.0 as usize].context)
    };
    let scope = &mut v8::ContextScope::new(scope, ctx);
    new_wrapper(scope, iface, id)
}

/// A node's wrapper, in the realm of the document it belongs to.
pub fn wrap_node<'s>(scope: &mut Scope<'s, '_>, node: NodeId) -> Result<v8::Local<'s, v8::Object>> {
    let host = host(scope);
    let (owner, iface) = {
        let dom = host.dom.borrow();
        let n = dom.node(node);
        (n.owner, crate::bindings::interface_for_node(n))
    };
    let realm = host
        .realm_of_document(owner)
        .unwrap_or_else(|| current_realm(scope));
    let key = WrapKey::Node(node);
    if let Some(obj) = cached(scope, &host, realm, key) {
        return Ok(obj);
    }
    let obj = make_in(scope, &host, realm, iface, node.0)?;
    let g = v8::Global::new(scope, obj);
    host.realms.borrow_mut()[realm.0 as usize]
        .wrappers
        .insert(key, Wrapper::Strong(g));
    Ok(obj)
}

pub fn wrap_platform<'s>(
    scope: &mut Scope<'s, '_>,
    r: PlatformRef,
) -> Result<v8::Local<'s, v8::Object>> {
    if idl::IS_NODE[r.iface as usize] {
        return wrap_node(scope, NodeId(r.id));
    }
    if Some(r.iface) == idl::GLOBAL {
        let obj = RealmId(r.id).to_js(scope)?;
        return v8::Local::<v8::Object>::try_from(obj).map_err(|_| Error::Thrown);
    }
    let host = host(scope);
    let realm = host
        .objects
        .borrow()
        .get(r.id as usize)
        .and_then(|o| o.as_ref().map(|o| o.realm))
        .unwrap_or_else(|| current_realm(scope));
    let key = WrapKey::Object(r.id);
    if let Some(obj) = cached(scope, &host, realm, key) {
        return Ok(obj);
    }
    let obj = make_in(scope, &host, realm, r.iface, r.id)?;
    keep_weak(scope, &host, realm, r.id, obj);
    Ok(obj)
}

/// What an interface's constructor made, attached to the object `new`
/// created.
pub trait Adopt {
    fn adopt(self, scope: &mut Scope<'_, '_>, obj: v8::Local<v8::Object>) -> Result<()>;
}

impl Adopt for NodeId {
    fn adopt(self, scope: &mut Scope<'_, '_>, obj: v8::Local<v8::Object>) -> Result<()> {
        let host = host(scope);
        let iface = {
            let dom = host.dom.borrow();
            crate::bindings::interface_for_node(dom.node(self))
        };
        set_fields(scope, obj, iface, self.0);
        let realm = current_realm(scope);
        let g = v8::Global::new(scope, obj);
        host.realms.borrow_mut()[realm.0 as usize]
            .wrappers
            .insert(WrapKey::Node(self), Wrapper::Strong(g));
        Ok(())
    }
}

impl Adopt for PlatformRef {
    fn adopt(self, scope: &mut Scope<'_, '_>, obj: v8::Local<v8::Object>) -> Result<()> {
        set_fields(scope, obj, self.iface, self.id);
        let host = host(scope);
        let realm = current_realm(scope);
        keep_weak(scope, &host, realm, self.id, obj);
        Ok(())
    }
}

pub fn adopt(
    scope: &mut Scope<'_, '_>,
    obj: v8::Local<v8::Object>,
    made: impl Adopt,
) -> Result<()> {
    made.adopt(scope, obj)
}

/// The text of an exception, with where it was thrown when known.
pub fn describe_exception(
    scope: &mut Scope<'_, '_>,
    exception: Value<'_>,
    message: Option<v8::Local<v8::Message>>,
) -> String {
    let text = exception
        .to_string(scope)
        .map(|s| s.to_rust_string_lossy(scope))
        .unwrap_or_else(|| "(exception)".into());
    match message {
        Some(m) => {
            let at = m
                .get_script_resource_name(scope)
                .and_then(|n| n.to_string(scope))
                .map(|n| n.to_rust_string_lossy(scope))
                .unwrap_or_default();
            let line = m.get_line_number(scope).unwrap_or(0);
            format!("{text} ({at}:{line})")
        }
        None => text,
    }
}
