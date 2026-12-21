#include <stdio.h>
#include <stddef.h>
#include <mujoco/mujoco.h>
#include <mujoco/mjxmacro.h>
int main(void) {
  printf("HEADER %d %d %d\n", (int)sizeof(mjtNum), mj_version(), (int)sizeof(mjtSize));
  printf("OPT timestep %zu\n", offsetof(mjOption, timestep));
  printf("OPT impratio %zu\n", offsetof(mjOption, impratio));
  printf("OPT tolerance %zu\n", offsetof(mjOption, tolerance));
  printf("OPT ls_tolerance %zu\n", offsetof(mjOption, ls_tolerance));
  printf("OPT noslip_tolerance %zu\n", offsetof(mjOption, noslip_tolerance));
  printf("OPT ccd_tolerance %zu\n", offsetof(mjOption, ccd_tolerance));
  printf("OPT sleep_tolerance %zu\n", offsetof(mjOption, sleep_tolerance));
  printf("OPT gravity %zu\n", offsetof(mjOption, gravity));
  printf("OPT wind %zu\n", offsetof(mjOption, wind));
  printf("OPT magnetic %zu\n", offsetof(mjOption, magnetic));
  printf("OPT density %zu\n", offsetof(mjOption, density));
  printf("OPT viscosity %zu\n", offsetof(mjOption, viscosity));
  printf("OPT o_margin %zu\n", offsetof(mjOption, o_margin));
  printf("OPT o_solref %zu\n", offsetof(mjOption, o_solref));
  printf("OPT o_solimp %zu\n", offsetof(mjOption, o_solimp));
  printf("OPT o_friction %zu\n", offsetof(mjOption, o_friction));
  printf("OPT integrator %zu\n", offsetof(mjOption, integrator));
  printf("OPT cone %zu\n", offsetof(mjOption, cone));
  printf("OPT jacobian %zu\n", offsetof(mjOption, jacobian));
  printf("OPT solver %zu\n", offsetof(mjOption, solver));
  printf("OPT iterations %zu\n", offsetof(mjOption, iterations));
  printf("OPT ls_iterations %zu\n", offsetof(mjOption, ls_iterations));
  printf("OPT noslip_iterations %zu\n", offsetof(mjOption, noslip_iterations));
  printf("OPT ccd_iterations %zu\n", offsetof(mjOption, ccd_iterations));
  printf("OPT disableflags %zu\n", offsetof(mjOption, disableflags));
  printf("OPT enableflags %zu\n", offsetof(mjOption, enableflags));
  printf("OPT disableactuator %zu\n", offsetof(mjOption, disableactuator));
  printf("OPT sdf_initpoints %zu\n", offsetof(mjOption, sdf_initpoints));
  printf("OPT sdf_iterations %zu\n", offsetof(mjOption, sdf_iterations));
  printf("OPT fricmix %zu\n", offsetof(mjOption, fricmix));
  printf("OPT solmix %zu\n", offsetof(mjOption, solmix));
  printf("OPTSIZE %zu\nVISSIZE %zu\nSTATSIZE %zu\nBOOLSIZE %zu\n", sizeof(mjOption), sizeof(mjVisual), sizeof(mjStatistic), sizeof(mjtBool));
  // mj_saveModel writes three flags after the structs: flg_gravcomp, flg_surfacevel, flg_adhesion.
  printf("NBOOL 3\n");
#define X(name) printf("SIZE %s\n", #name);
  MJMODEL_SIZES
#undef X
  {
#define VARS(S) int nuser_body=S, nuser_jnt=S, nuser_geom=S, nuser_site=S, nuser_cam=S, nuser_tendon=S, \
        nuser_actuator=S, nuser_sensor=S, nq=S, nv=S, na=S, nu=S, nmocap=S, nplastic=S; \
    (void)nuser_body;(void)nuser_jnt;(void)nuser_geom;(void)nuser_site;(void)nuser_cam;(void)nuser_tendon; \
    (void)nuser_actuator;(void)nuser_sensor;(void)nq;(void)nv;(void)na;(void)nu;(void)nmocap;(void)nplastic;
    long a[600], b[600]; int k;
    { VARS(7) k = 0;
#define X(type, name, nr, nc) a[k++] = (long)(nc);
    MJMODEL_POINTERS
#undef X
    }
    { VARS(11) k = 0;
#define X(type, name, nr, nc) b[k++] = (long)(nc);
    MJMODEL_POINTERS
#undef X
    }
    k = 0;
#define X(type, name, nr, nc) { if (a[k] != b[k]) printf("PTR %s %s %zu %s @%s\n", #name, #type, sizeof(type), #nr, #nc); else printf("PTR %s %s %zu %s %ld\n", #name, #type, sizeof(type), #nr, a[k]); k++; }
    MJMODEL_POINTERS
#undef X
  }
  return 0;
}
