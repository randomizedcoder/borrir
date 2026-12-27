; The publish through a callee. `br_vlan_add`'s pcpu stats are `Contained`
; in the kzalloc'd vlan object, and the publish that hands the object over
; is inside the module-defined callee `__vlan_add`, whose `store volatile`
; links the object into the tree: the caller only sees a borrow. Likewise
; `pktgen_add_device`'s flows are published by `add_dev_to_thread`, which
; passes `&pkt_dev->list` to `list_add_rcu` — defined in this module as a
; wrapper whose leaf `__list_add_rcu` does the store.
;
; The summary (`callee_publishes`) is derived from the callee's IR before
; any function is checked: a store of a parameter-derived pointer into
; memory the callee does not own (a global, a load, another parameter's
; object) publishes that parameter, and the caller's call then hands the
; argument and everything it holds off. A store into the callee's own
; stack is a containment, not a publish — what the callee owns cannot
; hand the caller's object over. The publish is transitive through
; module-defined callees and reaches through external declarations the
; same way a capture does (`nocapture` still promises no publish).
;
; The controls: the containing callee, the transitive chain whose leaf
; only contains, and the `nocapture` external all keep the caller's rows —
; the object is genuinely the caller's to drop. A callee that publishes
; the child alone does not clear the parent's row, only the child's.

%struct.s = type { ptr, ptr }
@g = global ptr null

declare noalias ptr @malloc(i64)
declare void @free(ptr)
declare void @ext_sink(ptr, ptr)
declare void @nocapture_use(ptr nocapture)

; `__vlan_add`'s shape: stores the parameter into memory it does not own.
define void @publish_callee(ptr %p) {
entry:
  store ptr %p, ptr @g
  ret void
}

; Containment, not a publish: the callee stores the parameter into its
; own stack.
define void @contain_callee(ptr %p) {
entry:
  %slot = alloca ptr
  store ptr %p, ptr %slot
  ret void
}

; `add_dev_to_thread` -> `list_add_rcu` -> `__list_add_rcu`: only the
; leaf stores.
define void @publish_mid(ptr %p) {
entry:
  call void @publish_leaf(ptr %p)
  ret void
}

define void @publish_leaf(ptr %p) {
entry:
  store ptr %p, ptr @g
  ret void
}

; The same chain, but the leaf only contains: nothing is published at
; any depth, so the caller keeps the object.
define void @contain_mid(ptr %p) {
entry:
  call void @contain_leaf(ptr %p)
  ret void
}

define void @contain_leaf(ptr %p) {
entry:
  %slot = alloca ptr
  store ptr %p, ptr %slot
  ret void
}

; The store happens in another translation unit.
define void @external_callee(ptr %p) {
entry:
  call void @ext_sink(ptr %p, ptr @g)
  ret void
}

; The external callee promises not to keep the pointer.
define void @nocapture_callee(ptr %p) {
entry:
  call void @nocapture_use(ptr %p)
  ret void
}

; The container and its field are handed off at the call.
define i32 @callee_publish() {
entry:
  %obj = call noalias ptr @malloc(i64 64)
  %buf = call noalias ptr @malloc(i64 32)
  %fld = getelementptr inbounds %struct.s, ptr %obj, i32 0, i32 1
  store ptr %buf, ptr %fld
  call void @publish_callee(ptr %obj)
  ret i32 0
}

; `br_vlan_add`'s shape: the publish on one path, the free on the other.
define i32 @publish_or_free(i1 %c) {
entry:
  %obj = call noalias ptr @malloc(i64 64)
  %buf = call noalias ptr @malloc(i64 32)
  %fld = getelementptr inbounds %struct.s, ptr %obj, i32 0, i32 1
  store ptr %buf, ptr %fld
  br i1 %c, label %pub, label %err
pub:
  call void @publish_callee(ptr %obj)
  ret i32 0
err:
  %fld2 = getelementptr inbounds %struct.s, ptr %obj, i32 0, i32 1
  %b = load ptr, ptr %fld2
  call void @free(ptr %b)
  call void @free(ptr %obj)
  ret i32 -1
}

; The transitive publish: only the leaf stores.
define i32 @callee_publish_transitive() {
entry:
  %obj = call noalias ptr @malloc(i64 64)
  %buf = call noalias ptr @malloc(i64 32)
  %fld = getelementptr inbounds %struct.s, ptr %obj, i32 0, i32 1
  store ptr %buf, ptr %fld
  call void @publish_mid(ptr %obj)
  ret i32 0
}

; The store happens in another translation unit, so the callee's own IR
; shows only the call.
define i32 @callee_publish_external() {
entry:
  %obj = call noalias ptr @malloc(i64 64)
  %buf = call noalias ptr @malloc(i64 32)
  %fld = getelementptr inbounds %struct.s, ptr %obj, i32 0, i32 1
  store ptr %buf, ptr %fld
  call void @external_callee(ptr %obj)
  ret i32 0
}

; Control: the callee only contains, so the object is still the caller's
; to drop — both the object and the field it holds keep their rows.
define i32 @contain_only() {
entry:
  %obj = call noalias ptr @malloc(i64 64)
  %buf = call noalias ptr @malloc(i64 32)
  %fld = getelementptr inbounds %struct.s, ptr %obj, i32 0, i32 1
  store ptr %buf, ptr %fld
  call void @contain_callee(ptr %obj)
  ret i32 0
}

; Control: the chain's leaf only contains, so nothing is published at
; any depth.
define i32 @transitive_contain_only() {
entry:
  %obj = call noalias ptr @malloc(i64 64)
  %buf = call noalias ptr @malloc(i64 32)
  %fld = getelementptr inbounds %struct.s, ptr %obj, i32 0, i32 1
  store ptr %buf, ptr %fld
  call void @contain_mid(ptr %obj)
  ret i32 0
}

; Control: the external callee promises `nocapture`, so it publishes
; nothing.
define i32 @publish_nocapture() {
entry:
  %obj = call noalias ptr @malloc(i64 64)
  %buf = call noalias ptr @malloc(i64 32)
  %fld = getelementptr inbounds %struct.s, ptr %obj, i32 0, i32 1
  store ptr %buf, ptr %fld
  call void @nocapture_callee(ptr %obj)
  ret i32 0
}

; The child is handed off but the parent is not: only the child's row
; clears.
define i32 @child_published_parent_leaks() {
entry:
  %obj = call noalias ptr @malloc(i64 64)
  %buf = call noalias ptr @malloc(i64 32)
  %fld = getelementptr inbounds %struct.s, ptr %obj, i32 0, i32 1
  store ptr %buf, ptr %fld
  call void @publish_callee(ptr %buf)
  ret i32 0
}
