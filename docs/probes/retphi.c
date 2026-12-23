/* controls: returning an allocation through a phi must stay clean
 *
 * Two already-correct shapes (per-edge return views on this branch).
 * They exist so the K-item refinements cannot regress them.
 */

extern void *malloc(unsigned long n);

/* the phi of the allocation and null, returned */
void *f(int c)
{
    void *p = c ? malloc(16) : 0;
    return p;           /* returning the allocation is the hand-off */
}

/* an early error return, then the allocation returned through the
 * merged-return phi */
void *g(int c, int d)
{
    void *p;
    if (d)
        return 0;
    p = malloc(16);
    if (!p)
        p = 0;
    if (c)
        return p;
    return p;
}
