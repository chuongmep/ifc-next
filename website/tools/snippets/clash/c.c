const char *req = "{\"op\":\"clash\",\"tests\":[{\"name\":\"beam in wall\",\"kind\":\"hard\","
                  "\"a\":{\"types\":[\"IfcBeam\"]},\"b\":{\"types\":[\"IfcWall\"]}}]}";
ifcnext_bytes json, bin;
if (ifcnext_call(m, req, NULL, 0, &json, &bin) == IFCNEXT_OK)
    printf("%.*s\n", (int)json.len, (const char *)json.ptr);
/* {"elements":3,…,"tests":[{…,"clashes":[{"a":{…,"name":"Wall A",…},"b":{…,"name":"Beam 1",…},…,"distance":-0.2,…},…],"count":2,…}],"units":"m"} */
ifcnext_free(json);
ifcnext_free(bin);
