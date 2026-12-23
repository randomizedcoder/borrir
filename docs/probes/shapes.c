/* Kernel C ownership shapes, compiled the xtcp2-harness way
 * (clang -O0 -Xclang -disable-O0-optnone -gline-tables-only, then
 * opt inferattrs, sroa, mem2reg, function-attrs, then the rules
 * annotations). See README.md in this directory.
 *
 * What each probe is FOR is written next to the probe. Expected
 * behaviour at the time of writing is in implementation-progress.md;
 * these files are the raw input, not the expectation.
 */

extern void *kmalloc(unsigned long size);
extern void kfree(void *ptr);

/* ---------- control: container_of is a plain getelementptr ----------
 * `(char *)m - 4` lowers to `getelementptr i8, ptr %m, -4`, not to a
 * ptrtoint/inttoptr pair, so provenance is kept and the use after free
 * through the member pointer is already found (E0002). This control
 * exists so a later refinement cannot silently stop tracking integer
 * round trips through clang's gep lowering.
 */
struct member { int x; };
struct container { int pad; struct member m; };

int uaf_via_container_of(struct member *m)
{
    struct container *c = (struct container *)
        ((char *)m - __builtin_offsetof(struct container, m));
    kfree(c);             /* frees the allocation m points into */
    return m->x;          /* use after free through m: E0002 */
}

/* ---------- rt6_insert_exception: the slot handed to a callee ----------
 * The local's address is passed to a callee that may write it, then
 * the local is reloaded and NULL-tested, and freed through the reload.
 * `followed_slots` excludes any slot in `registers_passed_on`, so the
 * reload is untracked, the kfree frees an untracked pointer, and the
 * kmalloc root stays live at the return: a false E0007.
 */
extern void fill(struct obj **res, unsigned long n);

int reload_null_test(unsigned long n)
{
    struct obj *local = kmalloc(n);
    if (!local)
        return -1;
    fill(&local, n);      /* callee may write the slot */
    if (local)            /* NULL test through a reload */
        kfree(local);
    return 0;
}

struct obj { long a; struct obj *next; };
