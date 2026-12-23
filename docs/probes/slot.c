/* frees-through-memory: the NFS rsi_free / `destroy(&w)` shape
 *
 * A frees-annotated argument names the STACK SLOT (or a heap field)
 * that holds the allocation, not the allocation itself. The free
 * applies to the slot's own roots (the alloca), the malloc root is
 * never freed, and the return reports a false E0007.
 */
extern void *malloc(unsigned long n);
extern void destroy(void **w);   /* rule: frees parameter 0, the pointee */

void f(unsigned long n)
{
    void *w = malloc(n);
    destroy(&w);                /* the callee frees what the slot holds */
}
