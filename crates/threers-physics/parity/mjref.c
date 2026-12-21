// MuJoCo's side of the parity harness: step a model and write its trajectory.
//
//     mjref scene.xml steps every out.txt
//     mjref scene.xml steps every out.txt perturb
//     mjref scene.xml bodies out.txt
//     mjref scene.xml contacts steps out.txt
//     mjref scene.xml inverse steps out.txt
//     mjref scene.xml state steps out.txt
//     mjref scene.xml light steps out.txt
//     mjref scene.xml octree geom out.txt
//     mjref scene.xml rayflex steps out.txt
//     mjref scene.xml lights steps out.txt
//     mjref scene.xml skins steps out.txt
//
// With `perturb`, every qpos is nudged by up to that much at the start
// (quaternions renormalized): MuJoCo against itself, the scene's noise
// floor — how far a run strays from a difference that small.
//
// The contacts form is for debugging collisions: after each step's
// mj_forward, one line per contact — step, geoms, distance, position and
// normal.
//
// The inverse form steps the model and after each step runs mj_forward
// then mj_inverse at that state, one line per step: step and qfrc_inverse.
//
// The state form, for debugging, writes after each step's mj_forward one
// line per quantity: "step name values...", for qpos, qvel, qacc,
// qfrc_actuator, qfrc_passive, qfrc_constraint and actuator_force.
//
// The light form is the state form's qpos and qvel alone, for models whose
// dense inertia matrix would take minutes to write.
//
// The rayflex form steps the model, then casts a fixed fan of rays at each
// flex with mj_rayFlex under each choice of parts: per ray, the flex, the
// choice, the ray, the distance, the nearest vertex and the normal.
//
// The octree form writes what the compiler built for a mesh or sdf geom's
// mesh: "N i" lines, an octree node's box, children and corner distances;
// "B i" lines, a node of the triangles' hierarchy (box, children, face);
// "V i" and "F i" lines, the mesh's vertices and faces; and a "G" line,
// the geom's box and bounding radius.
//
// The bodies form writes the compiled bodies, one line each: name, mass,
// centre of mass in the body's frame, and principal moments (sorted).
//
// A model with keyframes starts from its first. Every `every` steps (and at step 0) one line: time, qpos, qvel, sensordata
// and the contact count. Controls follow `parity_ctrl`, the same formula the
// Rust side uses, so both runs see the same inputs. Built and run by
// scripts/parity-reference.sh against a MuJoCo build.

#include <math.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

#include <mujoco/mujoco.h>

// Exported by the library, not declared in its header.
void mjv_updateActiveSkin(const mjModel* m, const mjData* d, mjvScene* scn, const mjvOption* opt);

// Actuator k's control at time t: a slow sine per actuator, inside its
// control range when it has one.
// Load a scene. What MJCF cannot say and the spec can is set from custom
// numerics before compiling: `flex_viscosity:NAME` (a particle flex's SPH
// viscosity, `mjsFlex.viscosity`).
static mjModel* load(const char* path, char* error, int nerror) {
  mjSpec* spec = mj_parseXML(path, NULL, error, nerror);
  if (!spec) {
    return NULL;
  }
  const char* prefix = "flex_viscosity:";
  for (mjsElement* el = mjs_firstElement(spec, mjOBJ_NUMERIC); el;
       el = mjs_nextElement(spec, el)) {
    const char* name = mjs_getString(mjs_getName(el));
    if (strncmp(name, prefix, strlen(prefix))) {
      continue;
    }
    mjsElement* fl = mjs_findElement(spec, mjOBJ_FLEX, name + strlen(prefix));
    const mjsNumeric* num = mjs_asNumeric(el);
    double v[1];
    if (!fl || mjs_getDouble(num->data, NULL) == NULL) {
      snprintf(error, nerror, "%s: no such flex, or no value", name);
      mj_deleteSpec(spec);
      return NULL;
    }
    v[0] = mjs_getDouble(num->data, NULL)[0];
    mjs_asFlex(fl)->viscosity = v[0];
  }
  mjModel* m = mj_compile(spec, NULL);
  if (!m) {
    snprintf(error, nerror, "%s", mjs_getError(spec));
  }
  mj_deleteSpec(spec);
  return m;
}

static double parity_ctrl(const mjModel* m, int k, double t) {
  double s = sin(2.0 * mjPI * 0.5 * (k + 1) * t);
  if (m->actuator_ctrllimited[k]) {
    double lo = m->actuator_ctrlrange[2 * k], hi = m->actuator_ctrlrange[2 * k + 1];
    return 0.5 * (lo + hi) + 0.5 * (hi - lo) * s;
  }
  return s;
}

static void row(FILE* f, const mjModel* m, const mjData* d) {
  fprintf(f, "%.17g", d->time);
  for (int i = 0; i < m->nq; i++) fprintf(f, " %.17g", d->qpos[i]);
  for (int i = 0; i < m->nv; i++) fprintf(f, " %.17g", d->qvel[i]);
  for (int i = 0; i < m->nsensordata; i++) fprintf(f, " %.17g", d->sensordata[i]);
  fprintf(f, " %lld\n", (long long)d->ncon);
}

static int cmp(const void* a, const void* b) {
  double x = *(const double*)a, y = *(const double*)b;
  return (x > y) - (x < y);
}

static int bodies(const mjModel* m, const char* path) {
  FILE* f = fopen(path, "w");
  if (!f) {
    perror(path);
    return 1;
  }
  for (int b = 1; b < m->nbody; b++) {
    double moments[3] = {m->body_inertia[3 * b], m->body_inertia[3 * b + 1],
                         m->body_inertia[3 * b + 2]};
    qsort(moments, 3, sizeof(double), cmp);
    fprintf(f, "%s %.17g %.17g %.17g %.17g %.17g %.17g %.17g\n", mj_id2name(m, mjOBJ_BODY, b),
            m->body_mass[b], m->body_ipos[3 * b], m->body_ipos[3 * b + 1], m->body_ipos[3 * b + 2],
            moments[0], moments[1], moments[2]);
  }
  fclose(f);
  return 0;
}

int main(int argc, char** argv) {
  // MuJoCo's first-party plugins (elasticity, actuators, sensors), when built.
  const char* plugins = getenv("MUJOCO_PLUGIN_DIR");
  if (plugins) mj_loadAllPluginLibraries(plugins, NULL);
  // The scene as MuJoCo's binary model (mj_saveModel), for the MJB reader.
  if (argc == 4 && !strcmp(argv[2], "mjb")) {
    char error[1000] = "";
    mjModel* m = load(argv[1], error, sizeof(error));
    if (!m) {
      fprintf(stderr, "%s: %s\n", argv[1], error);
      return 1;
    }
    mj_saveModel(m, argv[3], NULL, 0);
    mj_deleteModel(m);
    // The plugin registry the file's slot numbers refer to: an MJB names
    // plugins only by the slot this process registered them at.
    char path[2000];
    snprintf(path, sizeof(path), "%s.plugins", argv[3]);
    FILE* fp = fopen(path, "w");
    if (!fp) return 1;
    for (int i = 0; i < mjp_pluginCount(); i++) {
      fprintf(fp, "%d %s\n", i, mjp_getPluginAtSlot(i)->name);
    }
    fclose(fp);
    return 0;
  }
  if (argc == 5 && !strcmp(argv[2], "octree")) {
    char error[1000] = "";
    mjModel* m = load(argv[1], error, sizeof(error));
    if (!m) {
      fprintf(stderr, "%s: %s\n", argv[1], error);
      return 1;
    }
    FILE* f = fopen(argv[4], "w");
    if (!f) {
      perror(argv[4]);
      return 1;
    }
    int g = atoi(argv[3]);
    int mesh = m->geom_dataid[g];
    int oa = m->mesh_octadr[mesh];
    for (int i = 0; oa >= 0 && i < m->mesh_octnum[mesh]; i++) {
      fprintf(f, "N %d", i);
      for (int k = 0; k < 6; k++) fprintf(f, " %.17g", m->oct_aabb[6 * (oa + i) + k]);
      for (int k = 0; k < 8; k++) fprintf(f, " %d", m->oct_child[8 * (oa + i) + k]);
      for (int k = 0; k < 8; k++) fprintf(f, " %.17g", m->oct_coeff[8 * (oa + i) + k]);
      fprintf(f, "\n");
    }
    int ba = m->mesh_bvhadr[mesh];
    for (int i = 0; ba >= 0 && i < m->mesh_bvhnum[mesh]; i++) {
      fprintf(f, "B %d", i);
      for (int k = 0; k < 6; k++) fprintf(f, " %.17g", m->bvh_aabb[6 * (ba + i) + k]);
      fprintf(f, " %d %d %d\n", m->bvh_child[2 * (ba + i)], m->bvh_child[2 * (ba + i) + 1],
              m->bvh_nodeid[ba + i]);
    }
    for (int i = 0; i < m->mesh_vertnum[mesh]; i++) {
      const float* v = m->mesh_vert + 3 * (m->mesh_vertadr[mesh] + i);
      fprintf(f, "V %d %.9g %.9g %.9g\n", i, v[0], v[1], v[2]);
    }
    for (int i = 0; i < m->mesh_facenum[mesh]; i++) {
      const int* fc = m->mesh_face + 3 * (m->mesh_faceadr[mesh] + i);
      fprintf(f, "F %d %d %d %d\n", i, fc[0], fc[1], fc[2]);
    }
    fprintf(f, "G");
    for (int k = 0; k < 6; k++) fprintf(f, " %.17g", m->geom_aabb[6 * g + k]);
    fprintf(f, " %.17g\n", m->geom_rbound[g]);
    fclose(f);
    mj_deleteModel(m);
    return 0;
  }
  if (argc == 4 && !strcmp(argv[2], "bodies")) {
    char error[1000] = "";
    mjModel* m = load(argv[1], error, sizeof(error));
    if (!m) {
      fprintf(stderr, "%s: %s\n", argv[1], error);
      return 1;
    }
    int r = bodies(m, argv[3]);
    mj_deleteModel(m);
    return r;
  }
  if (argc == 5 && !strcmp(argv[2], "skins")) {
    char error[1000] = "";
    mjModel* m = load(argv[1], error, sizeof(error));
    if (!m) {
      fprintf(stderr, "%s: %s\n", argv[1], error);
      return 1;
    }
    mjData* d = mj_makeData(m);
    mjvScene scn;
    mjv_defaultScene(&scn);
    mjv_makeScene(m, &scn, 100);
    mjvOption opt;
    mjv_defaultOption(&opt);
    FILE* f = fopen(argv[4], "w");
    if (!f) {
      perror(argv[4]);
      return 1;
    }
    if (m->nkey > 0) mj_resetDataKeyframe(m, d, 0);
    int steps = atoi(argv[3]);
    for (int s = 0; s <= steps; s++) {
      if (s > 0) {
        for (int k = 0; k < m->nu; k++) d->ctrl[k] = parity_ctrl(m, k, d->time);
        mj_step(m, d);
      }
      mj_forward(m, d);
      mjv_updateActiveSkin(m, d, &scn, &opt);
      fprintf(f, "%d", s);
      for (int i = 0; i < 3 * m->nskinvert; i++) fprintf(f, " %.9g", scn.skinvert[i]);
      for (int i = 0; i < 3 * m->nskinvert; i++) fprintf(f, " %.9g", scn.skinnormal[i]);
      fprintf(f, "\n");
    }
    fclose(f);
    mjv_freeScene(&scn);
    mj_deleteData(d);
    mj_deleteModel(m);
    return 0;
  }

  if (argc == 5 && !strcmp(argv[2], "lights")) {
    char error[1000] = "";
    mjModel* m = load(argv[1], error, sizeof(error));
    if (!m) {
      fprintf(stderr, "%s: %s\n", argv[1], error);
      return 1;
    }
    mjData* d = mj_makeData(m);
    FILE* f = fopen(argv[4], "w");
    if (!f) {
      perror(argv[4]);
      return 1;
    }
    if (m->nkey > 0) mj_resetDataKeyframe(m, d, 0);
    int steps = atoi(argv[3]);
    for (int s = 0; s <= steps; s++) {
      if (s > 0) {
        for (int k = 0; k < m->nu; k++) d->ctrl[k] = parity_ctrl(m, k, d->time);
        mj_step(m, d);
      }
      mj_forward(m, d);
      fprintf(f, "%d", s);
      for (int i = 0; i < 3 * m->nlight; i++) fprintf(f, " %.17g", d->light_xpos[i]);
      for (int i = 0; i < 3 * m->nlight; i++) fprintf(f, " %.17g", d->light_xdir[i]);
      fprintf(f, "\n");
    }
    fclose(f);
    mj_deleteData(d);
    mj_deleteModel(m);
    return 0;
  }

  if (argc == 5 && !strcmp(argv[2], "rayflex")) {
    char error[1000] = "";
    mjModel* m = load(argv[1], error, sizeof(error));
    if (!m) {
      fprintf(stderr, "%s: %s\n", argv[1], error);
      return 1;
    }
    mjData* d = mj_makeData(m);
    FILE* f = fopen(argv[4], "w");
    if (!f) {
      perror(argv[4]);
      return 1;
    }
    if (m->nkey > 0) mj_resetDataKeyframe(m, d, 0);
    int steps = atoi(argv[3]);
    for (int s = 0; s < steps; s++) {
      for (int k = 0; k < m->nu; k++) d->ctrl[k] = parity_ctrl(m, k, d->time);
      mj_step(m, d);
    }
    mj_forward(m, d);
    // vert, edge, face, skin, layer
    static const int parts[7][5] = {{1, 0, 0, 0, 0}, {0, 1, 0, 0, 0}, {0, 0, 1, 0, 0},
                                    {0, 0, 1, 0, 1}, {0, 0, 0, 1, 0}, {1, 1, 1, 0, 0},
                                    {1, 0, 0, 1, 0}};
    for (int fl = 0; fl < m->nflex; fl++) {
      const mjtNum* x = d->flexvert_xpos + 3*m->flex_vertadr[fl];
      int n = m->flex_vertnum[fl];
      mjtNum c[3] = {0, 0, 0}, lo[3], hi[3];
      for (int i = 0; i < n; i++) {
        for (int j = 0; j < 3; j++) {
          c[j] += x[3*i+j];
          if (i == 0 || x[3*i+j] < lo[j]) lo[j] = x[3*i+j];
          if (i == 0 || x[3*i+j] > hi[j]) hi[j] = x[3*i+j];
        }
      }
      mjtNum e = 0;
      for (int j = 0; j < 3; j++) {
        c[j] /= n;
        if ((hi[j] - lo[j]) / 2 > e) e = (hi[j] - lo[j]) / 2;
      }
      e += m->flex_radius[fl];
      for (int p = 0; p < 7; p++) {
        for (int k = 0; k < 98; k++) {
          int r = k % 49;
          mjtNum a = (mjtNum)(r % 7 - 3) / 3 * 0.8, b = (mjtNum)(r / 7 - 3) / 3 * 0.8;
          mjtNum pnt[3], vec[3];
          if (k < 49) {
            pnt[0] = c[0] + e*a; pnt[1] = c[1] + e*b; pnt[2] = c[2] + e*2;
            vec[0] = 0.05*a; vec[1] = -0.03*b; vec[2] = -1;
          } else {
            pnt[0] = c[0] + e*2; pnt[1] = c[1] + e*a; pnt[2] = c[2] + e*b;
            vec[0] = -1; vec[1] = 0.02*b; vec[2] = 0.04*a;
          }
          int vid;
          mjtNum nrm[3];
          mjtNum dist = mj_rayFlex(m, d, parts[p][4], parts[p][0], parts[p][1], parts[p][2],
                                   parts[p][3], fl, pnt, vec, &vid, nrm);
          fprintf(f, "%d %d %d %.17g %d %.17g %.17g %.17g\n", fl, p, k, dist, vid,
                  nrm[0], nrm[1], nrm[2]);
        }
      }
    }
    fclose(f);
    mj_deleteData(d);
    mj_deleteModel(m);
    return 0;
  }

  if (argc == 5 && !strcmp(argv[2], "inverse")) {
    char error[1000] = "";
    mjModel* m = load(argv[1], error, sizeof(error));
    if (!m) {
      fprintf(stderr, "%s: %s\n", argv[1], error);
      return 1;
    }
    mjData* d = mj_makeData(m);
    FILE* f = fopen(argv[4], "w");
    if (!f) {
      perror(argv[4]);
      return 1;
    }
    if (m->nkey > 0) mj_resetDataKeyframe(m, d, 0);
    int steps = atoi(argv[3]);
    for (int s = 0; s <= steps; s++) {
      if (s > 0) {
        for (int k = 0; k < m->nu; k++) d->ctrl[k] = parity_ctrl(m, k, d->time);
        mj_step(m, d);
      }
      mj_forward(m, d);
      mj_inverse(m, d);
      fprintf(f, "%d", s);
      for (int i = 0; i < m->nv; i++) fprintf(f, " %.17g", d->qfrc_inverse[i]);
      fprintf(f, "\n");
    }
    fclose(f);
    mj_deleteData(d);
    mj_deleteModel(m);
    return 0;
  }
  if (argc == 5 && (!strcmp(argv[2], "state") || !strcmp(argv[2], "light"))) {
    int light = !strcmp(argv[2], "light");
    char error[1000] = "";
    mjModel* m = load(argv[1], error, sizeof(error));
    if (!m) {
      fprintf(stderr, "%s: %s\n", argv[1], error);
      return 1;
    }
    mjData* d = mj_makeData(m);
    FILE* f = fopen(argv[4], "w");
    if (!f) {
      perror(argv[4]);
      return 1;
    }
    if (m->nkey > 0) mj_resetDataKeyframe(m, d, 0);
    int steps = atoi(argv[3]);
    for (int s = 0; s <= steps; s++) {
      if (s > 0) {
        for (int k = 0; k < m->nu; k++) d->ctrl[k] = parity_ctrl(m, k, d->time);
        mj_step(m, d);
      }
      for (int k = 0; k < m->nu; k++) d->ctrl[k] = parity_ctrl(m, k, d->time);
      mj_forward(m, d);
      const char* names[10] = {"qpos", "qvel", "qacc", "qfrc_actuator", "qfrc_passive",
                               "qfrc_constraint", "actuator_force", "act", "act_dot",
                               "sensordata"};
      const mjtNum* vals[10] = {d->qpos, d->qvel, d->qacc, d->qfrc_actuator, d->qfrc_passive,
                                d->qfrc_constraint, d->actuator_force, d->act, d->act_dot,
                                d->sensordata};
      int sizes[10] = {(int)m->nq, (int)m->nv, (int)m->nv, (int)m->nv, (int)m->nv, (int)m->nv,
                       (int)m->nout, (int)m->na, (int)m->na, (int)m->nsensordata};
      for (int q = 0; q < (light ? 2 : 10); q++) {
        fprintf(f, "%d %s", s, names[q]);
        for (int i = 0; i < sizes[q]; i++) fprintf(f, " %.17g", vals[q][i]);
        fprintf(f, "\n");
      }
      if (light) continue;
      // the smooth dynamics' terms, and the lower triangle of the dense inertia matrix
      const char* snames[9] = {"qfrc_bias", "qfrc_smooth", "xpos", "xquat", "xipos", "ximat",
                               "cinert", "cdof", "geom_xmat"};
      const mjtNum* svals[9] = {d->qfrc_bias, d->qfrc_smooth, d->xpos, d->xquat, d->xipos,
                                d->ximat, d->cinert, d->cdof, d->geom_xmat};
      int ssizes[9] = {(int)m->nv, (int)m->nv, 3 * (int)m->nbody, 4 * (int)m->nbody,
                       3 * (int)m->nbody, 9 * (int)m->nbody, 10 * (int)m->nbody, 6 * (int)m->nv,
                       9 * (int)m->ngeom};
      for (int q = 0; q < 9; q++) {
        fprintf(f, "%d %s", s, snames[q]);
        for (int i = 0; i < ssizes[q]; i++) fprintf(f, " %.17g", svals[q][i]);
        fprintf(f, "\n");
      }
      {
        mjtNum* full = (mjtNum*)malloc(sizeof(mjtNum) * m->nv * m->nv);
        mj_fullM(m, d, full);
        fprintf(f, "%d qM", s);
        for (int i = 0; i < m->nv; i++)
          for (int j = 0; j <= i; j++) fprintf(f, " %.17g", full[i * m->nv + j]);
        fprintf(f, "\n");
        free(full);
      }
      fprintf(f, "%d niter %d %d %d %d\n", s, d->nisland, d->solver_niter[0], d->solver_niter[1],
              d->solver_niter[2]);
      const char* enames[6] = {"efc_pos", "efc_margin", "efc_D", "efc_R", "efc_aref", "efc_force"};
      const mjtNum* evals[6] = {d->efc_pos, d->efc_margin, d->efc_D, d->efc_R, d->efc_aref,
                                d->efc_force};
      for (int q = 0; q < 6; q++) {
        fprintf(f, "%d %s", s, enames[q]);
        for (int i = 0; i < d->nefc; i++) fprintf(f, " %.17g", evals[q][i]);
        fprintf(f, "\n");
      }
      fprintf(f, "%d geom_xpos", s);
      for (int i = 0; i < 3 * m->ngeom; i++) fprintf(f, " %.17g", d->geom_xpos[i]);
      fprintf(f, "\n%d geom_xmat", s);
      for (int i = 0; i < 9 * m->ngeom; i++) fprintf(f, " %.17g", d->geom_xmat[i]);
      fprintf(f, "\n");
    }
    fclose(f);
    mj_deleteData(d);
    mj_deleteModel(m);
    return 0;
  }
  if (argc == 5 && !strcmp(argv[2], "contacts")) {
    char error[1000] = "";
    mjModel* m = load(argv[1], error, sizeof(error));
    if (!m) {
      fprintf(stderr, "%s: %s\n", argv[1], error);
      return 1;
    }
    mjData* d = mj_makeData(m);
    FILE* f = fopen(argv[4], "w");
    if (!f) {
      perror(argv[4]);
      return 1;
    }
    if (m->nkey > 0) mj_resetDataKeyframe(m, d, 0);
    int steps = atoi(argv[3]);
    for (int s = 0; s <= steps; s++) {
      if (s > 0) {
        for (int k = 0; k < m->nu; k++) d->ctrl[k] = parity_ctrl(m, k, d->time);
        mj_step(m, d);
      }
      mj_forward(m, d);
      for (int c = 0; c < d->ncon; c++) {
        const mjContact* con = d->contact + c;
        // a flex side as -1000 - element, or -100000 - vertex
        int id[2];
        for (int k = 0; k < 2; k++) {
          id[k] = con->geom[k] >= 0 ? con->geom[k] :
                  con->elem[k] >= 0 ? -1000 - con->elem[k] : -100000 - con->vert[k];
        }
        fprintf(f, "%d %d %d %.17g %.17g %.17g %.17g %.17g %.17g %.17g\n", s, id[0],
                id[1], con->dist, con->pos[0], con->pos[1], con->pos[2], con->frame[0],
                con->frame[1], con->frame[2]);
      }
    }
    fclose(f);
    mj_deleteData(d);
    mj_deleteModel(m);
    return 0;
  }
  if (argc != 5 && argc != 6) {
    fprintf(stderr, "usage: %s scene.xml steps every out.txt [perturb]\n", argv[0]);
    return 2;
  }
  char error[1000] = "";
  mjModel* m = load(argv[1], error, sizeof(error));
  if (!m) {
    fprintf(stderr, "%s: %s\n", argv[1], error);
    return 1;
  }
  mjData* d = mj_makeData(m);
  int steps = atoi(argv[2]), every = atoi(argv[3]);
  FILE* f = fopen(argv[4], "w");
  if (!f) {
    perror(argv[4]);
    return 1;
  }
  fprintf(f, "# mujoco %s nq %lld nv %lld nsensordata %lld nu %lld timestep %.17g\n",
          mj_versionString(), (long long)m->nq, (long long)m->nv,
          (long long)m->nsensordata, (long long)m->nu, m->opt.timestep);
  if (m->nkey > 0) mj_resetDataKeyframe(m, d, 0);
  if (argc == 6) {
    double eps = atof(argv[5]);
    unsigned int seed = 12345;
    for (int i = 0; i < m->nq; i++) {
      seed = seed * 1103515245u + 12345u;
      d->qpos[i] += eps * (2.0 * ((seed >> 8) & 0xFFFF) / 65535.0 - 1.0);
    }
    for (int j = 0; j < m->njnt; j++) {
      if (m->jnt_type[j] == mjJNT_FREE) mju_normalize4(d->qpos + m->jnt_qposadr[j] + 3);
      if (m->jnt_type[j] == mjJNT_BALL) mju_normalize4(d->qpos + m->jnt_qposadr[j]);
    }
  }
  mj_forward(m, d);
  row(f, m, d);
  for (int s = 1; s <= steps; s++) {
    for (int k = 0; k < m->nu; k++) d->ctrl[k] = parity_ctrl(m, k, d->time);
    mj_step(m, d);
    if (s % every == 0) row(f, m, d);
  }
  fclose(f);
  mj_deleteData(d);
  mj_deleteModel(m);
  return 0;
}
