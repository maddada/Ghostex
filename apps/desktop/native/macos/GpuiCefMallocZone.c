// Lets Chromium take over malloc while other threads run.
//
// CDXC:CefRuntime 2026-12-23 WHY:
// Ghostex ended by itself about a second after it opened, without a crash report, in one of eight starts with a web page on screen. While `dlopen` runs, Chromium makes its own allocator the process's default malloc zone: it takes the system's zone off the list of zones and puts it back at the end. A `free` on another thread in between finds no zone that owns its memory and traps, as Chromium's allocator_shim_override_apple_default_zone.h says itself. Ghostex loads Chromium when the first page needs it, so its threads are running by then; right after a start one of them reads the installed fonts.
// Chromium puts its zone in the place of a default zone of this name and leaves the system's on the list. Chrome registers one before it has any threads (base/allocator/early_zone_registration_apple.cc). Theirs owns nothing, so making it the default has the same gap. This one owns what the system's zone owns, so it can take its place while threads run, right before the load, and one of the two is on the list all the time.

#include <mach/mach.h>
#include <malloc/malloc.h>
#include <stdbool.h>
#include <stddef.h>

static malloc_zone_t *system_zone;
static malloc_zone_t stand_in;
static malloc_introspection_t stand_in_introspect;

static malloc_zone_t *default_zone(void) {
  // `malloc_default_zone` answers with a zone that stands for the default one.
  vm_address_t *zones = NULL;
  unsigned count = 0;
  if (malloc_get_all_zones(mach_task_self(), NULL, &zones, &count) != KERN_SUCCESS || count == 0) {
    return NULL;
  }
  return (malloc_zone_t *)zones[0];
}

// A zone's functions get the zone they are of, which holds more than `malloc_zone_t` says.

static size_t zone_size(malloc_zone_t *zone, const void *ptr) {
  return system_zone->size(system_zone, ptr);
}

static void *zone_malloc(malloc_zone_t *zone, size_t size) {
  return system_zone->malloc(system_zone, size);
}

static void *zone_calloc(malloc_zone_t *zone, size_t count, size_t size) {
  return system_zone->calloc(system_zone, count, size);
}

static void *zone_valloc(malloc_zone_t *zone, size_t size) {
  return system_zone->valloc(system_zone, size);
}

static void *zone_realloc(malloc_zone_t *zone, void *ptr, size_t size) {
  return system_zone->realloc(system_zone, ptr, size);
}

static void *zone_memalign(malloc_zone_t *zone, size_t alignment, size_t size) {
  return system_zone->memalign(system_zone, alignment, size);
}

static void zone_free(malloc_zone_t *zone, void *ptr) { system_zone->free(system_zone, ptr); }

static void zone_free_definite_size(malloc_zone_t *zone, void *ptr, size_t size) {
  system_zone->free_definite_size(system_zone, ptr, size);
}

static unsigned zone_batch_malloc(malloc_zone_t *zone, size_t size, void **results, unsigned count) {
  return system_zone->batch_malloc(system_zone, size, results, count);
}

static void zone_batch_free(malloc_zone_t *zone, void **pointers, unsigned count) {
  system_zone->batch_free(system_zone, pointers, count);
}

static size_t zone_pressure_relief(malloc_zone_t *zone, size_t goal) { return 0; }

// The system's zone is on the list as well: it has the locks `fork` takes and the numbers tools read.

static kern_return_t zone_enumerator(task_t task, void *context, unsigned type_mask,
                                     vm_address_t zone_address, memory_reader_t reader,
                                     vm_range_recorder_t recorder) {
  return KERN_SUCCESS;
}

static size_t zone_good_size(malloc_zone_t *zone, size_t size) {
  return system_zone->introspect->good_size(system_zone, size);
}

static boolean_t zone_check(malloc_zone_t *zone) { return true; }
static void zone_print(malloc_zone_t *zone, boolean_t verbose) {}
static void zone_log(malloc_zone_t *zone, void *address) {}
static void zone_no_lock(malloc_zone_t *zone) {}
static void zone_statistics(malloc_zone_t *zone, malloc_statistics_t *stats) {
  *stats = (malloc_statistics_t){0};
}
static boolean_t zone_locked(malloc_zone_t *zone) { return false; }
static boolean_t zone_enable_discharge_checking(malloc_zone_t *zone) { return false; }
static void zone_disable_discharge_checking(malloc_zone_t *zone) {}
static void zone_discharge(malloc_zone_t *zone, void *memory) {}

/// Call it on the thread that loads Chromium, right before. Once is enough, also for a load that failed.
void GhostexGpuiCEFPrepareMalloc(void) {
  if (system_zone) {
    return;
  }
  // Chromium makes it too, and it has to exist before the default zone is another one.
  malloc_default_purgeable_zone();
  malloc_zone_t *zone = default_zone();
  if (!zone || zone->version < 6 || !zone->memalign || !zone->free_definite_size ||
      !zone->batch_malloc || !zone->batch_free) {
    return;
  }
  system_zone = zone;
  stand_in_introspect.enumerator = zone_enumerator;
  stand_in_introspect.good_size = zone_good_size;
  stand_in_introspect.check = zone_check;
  stand_in_introspect.print = zone_print;
  stand_in_introspect.log = zone_log;
  stand_in_introspect.force_lock = zone_no_lock;
  stand_in_introspect.force_unlock = zone_no_lock;
  stand_in_introspect.reinit_lock = zone_no_lock;
  stand_in_introspect.statistics = zone_statistics;
  stand_in_introspect.zone_locked = zone_locked;
  stand_in_introspect.enable_discharge_checking = zone_enable_discharge_checking;
  stand_in_introspect.disable_discharge_checking = zone_disable_discharge_checking;
  stand_in_introspect.discharge = zone_discharge;
  stand_in.size = zone_size;
  stand_in.malloc = zone_malloc;
  stand_in.calloc = zone_calloc;
  stand_in.valloc = zone_valloc;
  stand_in.free = zone_free;
  stand_in.realloc = zone_realloc;
  stand_in.batch_malloc = zone_batch_malloc;
  stand_in.batch_free = zone_batch_free;
  stand_in.memalign = zone_memalign;
  stand_in.free_definite_size = zone_free_definite_size;
  stand_in.pressure_relief = zone_pressure_relief;
  stand_in.introspect = &stand_in_introspect;
  // What it has functions for: the later versions add `claimed_address` (10) and `try_free_default` (13).
  stand_in.version = 9;
  stand_in.zone_name = "DelegatingDefaultZoneForPartitionAlloc";
  // A new zone goes to the end of the list, and the last one takes the place of one that leaves.
  malloc_zone_register(&stand_in);
  malloc_zone_unregister(system_zone);
  malloc_zone_register(system_zone);
}
