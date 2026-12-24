/* W0001 sources: untracked pointers that are never dereferenced
 *
 * Each of these synthesizes a pointer from an integer and reports
 * W0001 today. In the kernel these are ERR_PTR returns, pointer
 * tagging (xarray, lockless bit tags) and address arithmetic; the
 * result is compared, stored or returned, but never used for a memory
 * access in this function. The old xtcp2 postfilter classified every
 * W0001 as informational ("inttoptr provenance note").
 *
 * `return (void *)(long)-12;` (a compile-time constant) does NOT warn
 * already: it is the computed integer that triggers W0001.
 */

/* ERR_PTR of a computed error: `return ERR_PTR(err);` */
void *err_ptr(int err)
{
    return (void *)(long)-err;
}

/* tagged pointer: untag */
void *untag(void *p)
{
    return (void *)((unsigned long)p & ~1UL);
}

/* phys_to_virt style: constant add */
char *ptv(unsigned long p)
{
    return (char *)(p + 0xffff888000000000UL);
}

/* value tag: xa_mk_value style */
void *tag(void *p)
{
    return (void *)((unsigned long)p | 1UL);
}

/* The negative: the synthesized pointer is loaded through, so its
 * W0001 stays a warning — the gate's job is to keep this one. */
long loaded_through(unsigned long p)
{
    long *q = (long *)(p + 0xffff888000000000UL);
    return *q;
}
