/* guard re-read from memory: the udp_tunnel_nic_register shape
 *
 * `info->shared` is loaded and tested where the allocation happens
 * (load 1) and again where the allocation is handed off (load 3). The
 * flag is an immutable field, so load 1 true and load 3 false cannot
 * both happen; borrir's FlagGuards only knows integer PARAMETERS, so
 * on the load-3-false edge the kzalloc root still owns and the return
 * reports a false E0007.
 */
struct net_device { int dummy; void *udp_tunnel_nic; };
struct list_head { struct list_head *next, *prev; };
struct utn { struct net_device *dev; };
struct shared { struct list_head devices; struct utn *info; };
struct node { struct net_device *dev; struct list_head list; };
struct info { int flags; struct shared *shared; };

extern void *kzalloc(unsigned long n);
extern void kfree(void *p);
extern struct utn *utn_alloc(struct info *i, unsigned n);
extern void init_list(struct list_head *h);
extern void list_add_tail(struct list_head *n, struct list_head *h);
extern void get_rx(struct net_device *d);

int register_thing(struct net_device *dev, struct info *info, unsigned n)
{
    struct node *node = 0;
    struct utn *utn;

    if (info->shared) {                       /* load 1 */
        node = kzalloc(sizeof(struct node));
        if (!node)
            return -12;
        node->dev = dev;
    }

    if (info->shared && info->shared->info) { /* load 2 */
        utn = info->shared->info;
    } else {
        utn = utn_alloc(info, n);
        if (!utn) {
            kfree(node);
            return -12;
        }
    }

    if (info->shared) {                       /* load 3: guard re-read */
        if (!info->shared->info) {
            init_list(&info->shared->devices);
            info->shared->info = utn;
        }
        list_add_tail(&node->list, &info->shared->devices);
    }

    dev->udp_tunnel_nic = utn;

    if (!(info->flags & 1))
        get_rx(dev);

    return 0;
}
