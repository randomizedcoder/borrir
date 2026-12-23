/* error-band guard: the IS_ERR shape
 *
 * A rules-annotated allocator returns an error pointer (ERR_PTR) on
 * the failure path instead of allocating. The kernel's IS_ERR is
 * `(unsigned long)p >= (unsigned long)-MAX_ERRNO`, which reaches the
 * checker as an icmp against -4095 (older trees -4096) through the
 * usual zext/xor lifting chains. On the error edge nothing was
 * allocated, but the root is modelled unconditionally, so the error
 * return reports a false E0007.
 *
 * ZERO_OR_NULL_PTR is the same shape with the `<= 16` band
 * (ZERO_SIZE_PTR): `if ((unsigned long)p <= 16) return 0;`.
 */
extern void *kcalloc(unsigned long n);

long *f(unsigned long n)
{
    long *p = kcalloc(n);
    if ((unsigned long)p >= (unsigned long)-4095)   /* IS_ERR */
        return 0;
    p[0] = 1;
    return p;
}
